//! Building model values outside the crate, as a server or test double does,
//! and reading their serialized form back with the crate's own parsers.

use libtea_core::discovery::{DiscoveryServer, WellKnownEndpoint};
use libtea_core::enums::{
    ArtifactType, CleEventType, CollectionOwner, CollectionUpdateReasonType, IdentifierType,
    TeaErrorCode,
};
use libtea_core::model::{
    parse_artifact, parse_collection, parse_component_release, parse_product_release, Artifact,
    ArtifactFormat, Cle, CleDefinitions, CleEvent, CleSupportDefinition, CleVersionSpecifier,
    Collection, CollectionUpdateReason, Component, ComponentRef, ComponentRelease,
    ComponentReleaseWithCollection, Identifier, Product, ProductRelease,
    ProductReleaseWithCollection, ReleaseDistribution, TeaErrorBody,
};
use libtea_core::version::OrderedPriority;
use libtea_core::{
    ApiVersion, ArtifactId, Checksum, ChecksumAlgorithm, CollectionId, ComponentId,
    ComponentReleaseId, DiscoveryInfo, DistributionId, ProductId, ProductReleaseId, Purl,
    TeaTimestamp, TeaUuid, Tei, WellKnownDocument,
};
use uuid::Uuid;

const SHA256: &str = "9da736a1cdd27231e70187cbc67398d29ca0b714f885e7032da9f1fb247693c1";

fn uuid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn ts(text: &str) -> TeaTimestamp {
    TeaTimestamp::parse(text).unwrap()
}

fn artifact() -> Artifact {
    let mut external = ArtifactFormat::new("application/vnd.cyclonedx+json");
    external.url = Some("https://cdn.example.com/sbom.json".into());
    external.checksums = Some(vec![
        Checksum::new(ChecksumAlgorithm::Sha256, SHA256).unwrap()
    ]);
    let hosted = ArtifactFormat::new("application/vnd.cyclonedx+xml");
    let mut artifact = Artifact::new(
        ArtifactId::from_uuid(uuid(10)),
        1,
        ArtifactType::Bom,
        ts("2026-01-02T03:04:05Z"),
        vec![external, hosted],
    );
    artifact.name = Some("SBOM".into());
    artifact.distribution_ids = Some(vec![DistributionId::from_uuid(uuid(11))]);
    artifact
}

fn collection(id: CollectionId, owner: CollectionOwner) -> Collection {
    let mut reason = CollectionUpdateReason::new(CollectionUpdateReasonType::InitialRelease);
    reason.comment = Some("first".into());
    Collection::new(
        id,
        1,
        ts("2026-01-02T03:04:05Z"),
        owner,
        reason,
        vec![artifact()],
    )
}

#[test]
fn ids_wrap_any_uuid() {
    let raw = Uuid::parse_str("2FF3AE7C-8EAB-4E0B-9B8B-1A0C4C4C1C2D").unwrap();
    let id = ProductId::from_uuid(raw);
    assert_eq!(id.to_string(), "2ff3ae7c-8eab-4e0b-9b8b-1a0c4c4c1c2d");
    assert_eq!(ProductId::parse(&id.to_string()).unwrap(), id);
    assert_eq!(ProductId::from(raw), id);
    assert_eq!(TeaUuid::from(raw), *id.as_tea_uuid());
    assert_eq!(ArtifactId::from(raw).to_string(), id.to_string());
}

#[test]
fn artifact_and_collection_round_trip() {
    let artifact = artifact();
    artifact.validate().unwrap();
    let json = serde_json::to_vec(&artifact).unwrap();
    assert_eq!(parse_artifact(&json).unwrap(), artifact);

    let collection = collection(
        CollectionId::from_uuid(uuid(20)),
        CollectionOwner::ComponentRelease,
    );
    let json = serde_json::to_vec(&collection).unwrap();
    assert_eq!(parse_collection(&json).unwrap(), collection);
}

#[test]
fn absent_optional_properties_are_omitted_on_the_wire() {
    let format = ArtifactFormat::new("application/json");
    assert_eq!(
        serde_json::to_value(format).unwrap(),
        serde_json::json!({"mediaType": "application/json"})
    );
    let release = ProductRelease::new(
        ProductReleaseId::from_uuid(uuid(1)),
        ProductId::from_uuid(uuid(2)),
        "1.0",
        ts("2026-01-02T03:04:05Z"),
        vec![],
    );
    let value = serde_json::to_value(release).unwrap();
    for key in ["productName", "releaseDate", "preRelease", "identifiers"] {
        assert!(
            value.get(key).is_none(),
            "optional {key} must be absent, not null"
        );
    }
    let page = libtea_core::Page::new(Vec::<Product>::new(), false, None);
    assert!(serde_json::to_value(page)
        .unwrap()
        .get("nextPageToken")
        .is_none());
}

#[test]
fn constructed_artifact_is_still_validated() {
    let mut format = ArtifactFormat::new("application/json");
    format.url = Some("https://cdn.example.com/x".into());
    let artifact = Artifact::new(
        ArtifactId::from_uuid(uuid(1)),
        1,
        ArtifactType::Bom,
        ts("2026-01-02T03:04:05Z"),
        vec![format],
    );
    assert!(artifact.validate().is_err(), "a url without checksums");
}

#[test]
fn product_and_release_round_trip() {
    let purl = Identifier::new(IdentifierType::Purl, "pkg:maven/org.example/app@1.0.0");
    let product = Product::new(ProductId::from_uuid(uuid(1)), "App", vec![purl.clone()]);
    let json = serde_json::to_value(&product).unwrap();
    assert_eq!(
        json["identifiers"][0]["idValue"],
        "pkg:maven/org.example/app@1.0.0"
    );
    assert_eq!(serde_json::from_value::<Product>(json).unwrap(), product);

    let release_id = ProductReleaseId::from_uuid(uuid(2));
    let mut release = ProductRelease::new(
        release_id,
        product.uuid,
        "1.0.0",
        ts("2026-01-02T03:04:05Z"),
        vec![
            ComponentRef::new(ComponentId::from_uuid(uuid(3)), None),
            ComponentRef::new(
                ComponentId::from_uuid(uuid(4)),
                Some(ComponentReleaseId::from_uuid(uuid(5))),
            ),
        ],
    );
    release.product_name = Some("App".into());
    release.release_date = Some(ts("2026-01-01T00:00:00.5Z"));
    release.pre_release = Some(false);
    release.identifiers = Some(vec![purl]);
    let with = ProductReleaseWithCollection::new(
        release,
        collection(
            CollectionId::from_product_release(release_id),
            CollectionOwner::ProductRelease,
        ),
    );
    let json = serde_json::to_vec(&with).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(value["productName"], "App");
    assert_eq!(value["latestCollection"]["belongsTo"], "PRODUCT_RELEASE");
    assert_eq!(parse_product_release(&json).unwrap(), with);
}

#[test]
fn component_and_release_round_trip() {
    let component_id = ComponentId::from_uuid(uuid(1));
    let component = Component::new(component_id, "lib", Vec::new());
    let json = serde_json::to_value(&component).unwrap();
    assert_eq!(
        serde_json::from_value::<Component>(json).unwrap(),
        component
    );

    let mut distribution = ReleaseDistribution::new(DistributionId::from_uuid(uuid(2)));
    distribution.description = Some("jar".into());
    distribution.url = Some("https://repo.example.com/lib.jar".into());
    distribution.checksums = Some(vec![
        Checksum::new(ChecksumAlgorithm::Sha256, SHA256).unwrap()
    ]);
    let release_id = ComponentReleaseId::from_uuid(uuid(3));
    let mut release = ComponentRelease::new(
        release_id,
        component_id,
        "2.0.0",
        ts("2026-01-02T03:04:05Z"),
    );
    release.component_name = Some("lib".into());
    release.distributions = Some(vec![distribution]);
    let with = ComponentReleaseWithCollection::new(
        release,
        collection(
            CollectionId::from_component_release(release_id),
            CollectionOwner::ComponentRelease,
        ),
    );
    let json = serde_json::to_vec(&with).unwrap();
    assert_eq!(parse_component_release(&json).unwrap(), with);
}

#[test]
fn cle_and_error_round_trip() {
    let mut released = CleEvent::new(
        2,
        CleEventType::Released,
        ts("2026-01-01T00:00:00Z"),
        ts("2026-01-01T00:00:00Z"),
    );
    released.version = Some("1.0.0".into());
    let mut eos = CleEvent::new(
        1,
        CleEventType::EndOfSupport,
        ts("2027-01-01T00:00:00Z"),
        ts("2026-01-01T00:00:00Z"),
    );
    eos.versions = Some(vec![
        CleVersionSpecifier::version("1.0.0"),
        CleVersionSpecifier::range("vers:semver/<2.0.0"),
    ]);
    eos.support_id = Some("standard".into());
    let mut support = CleSupportDefinition::new("standard", "Standard support");
    support.url = Some("https://example.com/support".into());
    let mut cle = Cle::new(vec![released, eos]);
    cle.definitions = Some(CleDefinitions::new(Some(vec![support])));
    let json = serde_json::to_value(&cle).unwrap();
    assert_eq!(
        json["events"][1]["versions"][1]["range"],
        "vers:semver/<2.0.0"
    );
    assert_eq!(serde_json::from_value::<Cle>(json).unwrap(), cle);

    let mut error = TeaErrorBody::new(TeaErrorCode::ObjectUnknown);
    error.message = Some("no such product".into());
    let json = serde_json::to_vec(&error).unwrap();
    assert_eq!(TeaErrorBody::parse(&json).unwrap(), error);
}

#[test]
fn well_known_document_round_trip() {
    let v1 = ApiVersion::parse("1.0.0").unwrap();
    let first = WellKnownEndpoint::new("https://api.example.com", vec![v1.clone()]).unwrap();
    let mut second =
        WellKnownEndpoint::new("https://api2.example.com/mytea", vec![v1.clone()]).unwrap();
    second.priority = OrderedPriority::parse(0.5).unwrap();
    let doc = WellKnownDocument::new(vec![first, second]).unwrap();
    let json = serde_json::to_value(&doc).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "schemaVersion": 1,
            "endpoints": [
                {"url": "https://api.example.com", "versions": ["1.0.0"], "priority": 1.0},
                {"url": "https://api2.example.com/mytea", "versions": ["1.0.0"], "priority": 0.5}
            ]
        })
    );
    assert_eq!(
        WellKnownDocument::parse(&serde_json::to_vec(&doc).unwrap()).unwrap(),
        doc
    );

    assert!(WellKnownDocument::new(Vec::new()).is_err());
    assert!(WellKnownEndpoint::new("https://api.example.com", Vec::new()).is_err());
    assert!(WellKnownEndpoint::new("https://api.example.com/?x=1", vec![v1.clone()]).is_err());
    assert!(WellKnownEndpoint::new("not a url", vec![v1]).is_err());
}

#[test]
fn discovery_round_trip() {
    let v1 = ApiVersion::parse("1.0.0").unwrap();
    let mut server = DiscoveryServer::new("https://tea.example.com", vec![v1.clone()]).unwrap();
    server.priority = OrderedPriority::parse(0.8).unwrap();
    let info = DiscoveryInfo::new(ProductReleaseId::from_uuid(uuid(7)), vec![server]).unwrap();
    let json = serde_json::to_vec(&vec![info.clone()]).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(value[0]["productReleaseUuid"], uuid(7).to_string());
    assert_eq!(value[0]["servers"][0]["rootUrl"], "https://tea.example.com");
    assert_eq!(DiscoveryInfo::parse_list(&json).unwrap(), vec![info]);

    assert!(DiscoveryInfo::new(ProductReleaseId::from_uuid(uuid(7)), Vec::new()).is_err());
    assert!(DiscoveryServer::new("https://tea.example.com", Vec::new()).is_err());
    assert!(DiscoveryServer::new("ftp://tea.example.com", vec![v1]).is_err());
}

#[test]
fn purl_tei_round_trip() {
    let purl = Purl::parse("pkg:maven/org.apache.logging.log4j/log4j-core@2.24.3").unwrap();
    let tei = Tei::from_purl("tea.example.com", &purl).unwrap();
    assert!(tei.as_str().starts_with("tei://tea.example.com/purl/"));
    assert!(!tei.as_str().contains('='));
    tei.validate_registry().unwrap();
    assert_eq!(tei.purl().unwrap().unwrap(), purl);
    assert!(Tei::from_purl("bad domain", &purl).is_err());
    assert!(Tei::from_purl("example.com:443", &purl).is_err());
}
