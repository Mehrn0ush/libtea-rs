//! Wiremock coverage for the per-endpoint page-following helpers
//! (`Service::follow_*`) and the bulk fetches (`Service::get_products` and
//! friends).

use std::time::{Duration, Instant};

use futures_util::{Stream, StreamExt};
use libtea_client::{ClientError, FollowedPage, Limits, PageFollowLimits, PageFollowStop, Service};
use libtea_core::enums::{IdentifierType, ProductSort};
use libtea_core::{
    ArtifactId, ComponentId, ComponentReleaseId, DestinationPolicy, ListParams, ProductId,
    ProductReleaseId,
};
use url::Url;
use wiremock::matchers::{method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ID: &str = "2ff3ae7c-8eab-4e0b-9b8b-1a0c4c4c1c2d";
const IDS: [&str; 4] = [
    "11111111-1111-4111-8111-111111111111",
    "22222222-2222-4222-8222-222222222222",
    "33333333-3333-4333-8333-333333333333",
    "44444444-4444-4444-8444-444444444444",
];

fn service_with(server: &MockServer, max_in_flight: usize) -> Service {
    libtea_client::Client::builder()
        .limits(
            Limits::default()
                .with_initial_backoff(Duration::ZERO)
                .with_max_retries(0)
                .with_max_in_flight(max_in_flight)
                .with_request_timeout(Duration::from_secs(10))
                .with_connect_timeout(Duration::from_secs(2)),
        )
        .destination_policy(
            DestinationPolicy::allow_origin(&Url::parse(&server.uri()).unwrap()).unwrap(),
        )
        .build()
        .unwrap()
        .service(&server.uri(), "1.0.0")
        .unwrap()
}

fn service(server: &MockServer) -> Service {
    service_with(server, 8)
}

fn product(uuid: &str, name: &str) -> serde_json::Value {
    serde_json::json!({"uuid": uuid, "name": name, "identifiers": []})
}

fn product_page(has_next: bool, token: Option<&str>, names: &[&str]) -> serde_json::Value {
    serde_json::json!({
        "hasNext": has_next,
        "nextPageToken": token,
        "results": names.iter().map(|name| product(ID, name)).collect::<Vec<_>>()
    })
}

fn empty_page() -> serde_json::Value {
    serde_json::json!({"hasNext": false, "results": []})
}

fn collection(version: i64) -> serde_json::Value {
    serde_json::json!({
        "uuid": ID,
        "version": version,
        "createdDate": "2024-01-01T00:00:00Z",
        "belongsTo": "PRODUCT_RELEASE",
        "updateReason": {"type": "INITIAL_RELEASE"},
        "artifacts": []
    })
}

fn product_release(uuid: &str) -> serde_json::Value {
    serde_json::json!({
        "uuid": uuid,
        "product": ID,
        "version": "1.0.0",
        "createdDate": "2024-01-01T00:00:00Z",
        "components": [],
        "latestCollection": collection(1)
    })
}

fn component_release(uuid: &str) -> serde_json::Value {
    serde_json::json!({
        "uuid": uuid,
        "component": ID,
        "version": "1.0.0",
        "createdDate": "2024-01-01T00:00:00Z",
        "latestCollection": collection(1)
    })
}

fn artifact(uuid: &str) -> serde_json::Value {
    serde_json::json!({
        "uuid": uuid,
        "version": 1,
        "type": "BOM",
        "createdDate": "2024-01-01T00:00:00Z",
        "formats": [{
            "mediaType": "application/vnd.cyclonedx+json",
            "checksums": [{"algType": "SHA-256", "algValue": "0".repeat(64)}]
        }]
    })
}

async fn mount_json(server: &MockServer, p: String, body: serde_json::Value, delay_ms: u64) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(body)
                .set_delay(Duration::from_millis(delay_ms)),
        )
        .mount(server)
        .await;
}

async fn drain<T>(
    stream: impl Stream<Item = Result<FollowedPage<T>, ClientError>>,
) -> Vec<Result<FollowedPage<T>, ClientError>> {
    stream.collect().await
}

async fn requests(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

#[tokio::test]
async fn follow_products_sends_the_token_and_keeps_the_filters() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0.0/products"))
        .and(query_param("pageSize", "1"))
        .and(query_param("idType", "PURL"))
        .and(query_param_is_missing("pageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(product_page(
            true,
            Some("t2"),
            &["A"],
        )))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0.0/products"))
        .and(query_param("pageSize", "1"))
        .and(query_param("idType", "PURL"))
        .and(query_param("pageToken", "t2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(product_page(
            true,
            Some("t3"),
            &["B"],
        )))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0.0/products"))
        .and(query_param("pageToken", "t3"))
        .respond_with(ResponseTemplate::new(200).set_body_json(product_page(false, None, &["C"])))
        .expect(1)
        .mount(&server)
        .await;

    let query = ListParams::<ProductSort>::default()
        .with_page_size(1)
        .with_id_type(IdentifierType::Purl);
    let pages =
        drain(service(&server).follow_query_products(&query, PageFollowLimits::default())).await;
    let pages: Vec<_> = pages.into_iter().map(Result::unwrap).collect();
    let names: Vec<_> = pages
        .iter()
        .flat_map(|page| page.page.results.iter().map(|p| p.name.as_str()))
        .collect();
    assert_eq!(names, ["A", "B", "C"]);
    assert!(pages[0].stop.is_none());
    assert!(pages[1].stop.is_none());
    assert_eq!(pages[2].stop, Some(PageFollowStop::Exhausted));
}

#[tokio::test]
async fn follow_stops_at_max_pages() {
    let server = MockServer::start().await;
    for (from, to) in [("a", "b"), ("b", "c"), ("c", "d")] {
        Mock::given(method("GET"))
            .and(path("/v1.0.0/products"))
            .and(query_param("pageToken", from))
            .respond_with(ResponseTemplate::new(200).set_body_json(product_page(
                true,
                Some(to),
                &["X"],
            )))
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path("/v1.0.0/products"))
        .and(query_param_is_missing("pageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(product_page(
            true,
            Some("a"),
            &["X"],
        )))
        .mount(&server)
        .await;

    let limits = PageFollowLimits::default().with_max_pages(3);
    let pages = drain(service(&server).follow_query_products(&ListParams::default(), limits)).await;
    assert_eq!(pages.len(), 3);
    assert_eq!(
        pages.last().unwrap().as_ref().unwrap().stop,
        Some(PageFollowStop::MaxPages)
    );
    assert_eq!(requests(&server).await, 3);
}

#[tokio::test]
async fn follow_stops_at_max_items() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0.0/products"))
        .respond_with(ResponseTemplate::new(200).set_body_json(product_page(
            true,
            Some("next"),
            &["X", "Y", "Z"],
        )))
        .mount(&server)
        .await;

    let limits = PageFollowLimits::default().with_max_items(2);
    let pages = drain(service(&server).follow_query_products(&ListParams::default(), limits)).await;
    assert_eq!(pages.len(), 1);
    let only = pages.into_iter().next().unwrap().unwrap();
    // The page that crosses the limit is yielded whole.
    assert_eq!(only.page.results.len(), 3);
    assert_eq!(only.stop, Some(PageFollowStop::MaxItems));
    assert_eq!(requests(&server).await, 1);
}

#[tokio::test]
async fn follow_stops_on_a_repeated_token() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0.0/component/{ID}/releases")))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "hasNext": true,
            "nextPageToken": "loop",
            "results": [component_release(ID)]
        })))
        .expect(2)
        .mount(&server)
        .await;

    let pages = drain(service(&server).follow_list_component_releases(
        ComponentId::parse(ID).unwrap(),
        &ListParams::default(),
        PageFollowLimits::default(),
    ))
    .await;
    assert_eq!(pages.len(), 2);
    assert!(pages[0].as_ref().unwrap().stop.is_none());
    assert_eq!(
        pages[1].as_ref().unwrap().stop,
        Some(PageFollowStop::RepeatedToken)
    );
}

#[tokio::test]
async fn follow_yields_an_error_once_and_ends() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1.0.0/products"))
        .and(query_param_is_missing("pageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(product_page(
            true,
            Some("t2"),
            &["A"],
        )))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1.0.0/products"))
        .and(query_param("pageToken", "t2"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;

    let pages = drain(
        service(&server).follow_query_products(&ListParams::default(), PageFollowLimits::default()),
    )
    .await;
    assert_eq!(pages.len(), 2);
    assert!(pages[0].is_ok());
    assert!(
        matches!(pages[1], Err(ClientError::Api { status: 500, .. })),
        "{:?}",
        pages[1]
    );
    assert_eq!(requests(&server).await, 2);
}

#[tokio::test]
async fn follow_rejects_invalid_params_without_a_request() {
    let server = MockServer::start().await;
    let mut query = ListParams::<ProductSort>::default();
    query.id_value = Some("value-without-type".into());
    let pages =
        drain(service(&server).follow_query_products(&query, PageFollowLimits::default())).await;
    assert_eq!(pages.len(), 1);
    assert!(pages[0].is_err());
    assert_eq!(requests(&server).await, 0);
}

#[tokio::test]
async fn follow_collections_validates_every_collection() {
    let server = MockServer::start().await;
    mount_json(
        &server,
        format!("/v1.0.0/productRelease/{ID}/collections"),
        serde_json::json!({"hasNext": false, "results": [collection(0)]}),
        0,
    )
    .await;
    let pages = drain(service(&server).follow_list_product_release_collections(
        ProductReleaseId::parse(ID).unwrap(),
        &ListParams::default(),
        PageFollowLimits::default(),
    ))
    .await;
    assert_eq!(pages.len(), 1);
    assert!(
        matches!(pages[0], Err(ClientError::Model(_))),
        "{:?}",
        pages[0]
    );
}

#[tokio::test]
async fn every_follow_helper_calls_its_endpoint() {
    let server = MockServer::start().await;
    for p in [
        format!("/v1.0.0/product/{ID}/releases"),
        "/v1.0.0/productReleases".to_owned(),
        format!("/v1.0.0/productRelease/{ID}/collections"),
        "/v1.0.0/components".to_owned(),
        format!("/v1.0.0/component/{ID}/releases"),
        "/v1.0.0/componentReleases".to_owned(),
        format!("/v1.0.0/componentRelease/{ID}/collections"),
    ] {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_json(empty_page()))
            .expect(1)
            .mount(&server)
            .await;
    }
    let service = service(&server);
    let limits = PageFollowLimits::default();

    fn exhausted<T>(pages: Vec<Result<FollowedPage<T>, ClientError>>) {
        assert_eq!(pages.len(), 1);
        assert_eq!(
            pages.into_iter().next().unwrap().unwrap().stop,
            Some(PageFollowStop::Exhausted)
        );
    }
    exhausted(
        drain(service.follow_list_product_releases(
            ProductId::parse(ID).unwrap(),
            &ListParams::default(),
            limits,
        ))
        .await,
    );
    exhausted(drain(service.follow_query_product_releases(&ListParams::default(), limits)).await);
    exhausted(
        drain(service.follow_list_product_release_collections(
            ProductReleaseId::parse(ID).unwrap(),
            &ListParams::default(),
            limits,
        ))
        .await,
    );
    exhausted(drain(service.follow_query_components(&ListParams::default(), limits)).await);
    exhausted(
        drain(service.follow_list_component_releases(
            ComponentId::parse(ID).unwrap(),
            &ListParams::default(),
            limits,
        ))
        .await,
    );
    exhausted(drain(service.follow_query_component_releases(&ListParams::default(), limits)).await);
    exhausted(
        drain(service.follow_list_component_release_collections(
            ComponentReleaseId::parse(ID).unwrap(),
            &ListParams::default(),
            limits,
        ))
        .await,
    );
}

#[tokio::test]
async fn bulk_results_keep_input_order_when_responses_arrive_out_of_order() {
    let server = MockServer::start().await;
    // The first id answers last and the last answers first.
    for (index, id) in IDS.iter().enumerate() {
        let delay = 100 * (IDS.len() - index) as u64;
        mount_json(
            &server,
            format!("/v1.0.0/product/{id}"),
            product(id, &format!("p{index}")),
            delay,
        )
        .await;
    }
    let ids: Vec<_> = IDS.iter().map(|id| ProductId::parse(id).unwrap()).collect();
    let results = service(&server).get_products(&ids).await;
    let got: Vec<_> = results
        .into_iter()
        .map(|result| result.unwrap().uuid.to_string())
        .collect();
    assert_eq!(got, IDS);
}

#[tokio::test]
async fn bulk_reports_each_failure_in_its_own_slot() {
    let server = MockServer::start().await;
    mount_json(
        &server,
        format!("/v1.0.0/product/{}", IDS[0]),
        product(IDS[0], "a"),
        0,
    )
    .await;
    Mock::given(method("GET"))
        .and(path(format!("/v1.0.0/product/{}", IDS[1])))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_json(serde_json::json!({"error": "OBJECT_NOT_FOUND"})),
        )
        .mount(&server)
        .await;
    mount_json(
        &server,
        format!("/v1.0.0/product/{}", IDS[2]),
        product(IDS[2], "c"),
        0,
    )
    .await;

    let ids: Vec<_> = IDS[..3]
        .iter()
        .map(|id| ProductId::parse(id).unwrap())
        .collect();
    let results = service(&server).get_products(&ids).await;
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].as_ref().unwrap().name, "a");
    assert!(
        matches!(&results[1], Err(ClientError::Api { status: 404, .. })),
        "{:?}",
        results[1]
    );
    assert_eq!(results[2].as_ref().unwrap().name, "c");
    // Every id was requested even though one failed.
    assert_eq!(requests(&server).await, 3);

    // Collecting into `Result<Vec<_>, _>` yields the first error in input order.
    let first: Result<Vec<_>, _> = results.into_iter().collect();
    assert!(matches!(first, Err(ClientError::Api { status: 404, .. })));
}

#[tokio::test]
async fn bulk_respects_max_in_flight() {
    const DELAY: u64 = 300;
    let server = MockServer::start().await;
    for id in IDS {
        mount_json(
            &server,
            format!("/v1.0.0/product/{id}"),
            product(id, id),
            DELAY,
        )
        .await;
    }
    let ids: Vec<ProductId> = IDS.iter().map(|id| ProductId::parse(id).unwrap()).collect();

    // Two at a time: four requests take at least two rounds.
    let service = service_with(&server, 2);
    let bulk_ids = ids.clone();
    // Spawning also proves the future is `Send`.
    let task = tokio::spawn(async move { service.get_products(&bulk_ids).await });
    tokio::time::sleep(Duration::from_millis(DELAY / 2)).await;
    assert_eq!(requests(&server).await, 2, "only two requests in flight");
    let started = Instant::now();
    let results = task.await.unwrap();
    assert!(results.iter().all(Result::is_ok));
    assert!(
        started.elapsed() >= Duration::from_millis(DELAY),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(requests(&server).await, 4);

    // With room for all four they run together: one round, not four.
    let started = Instant::now();
    let results = service_with(&server, 4).get_products(&ids).await;
    assert!(results.iter().all(Result::is_ok));
    assert!(
        started.elapsed() < Duration::from_millis(DELAY * 4),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn bulk_with_no_ids_sends_nothing() {
    let server = MockServer::start().await;
    let service = service(&server);
    assert!(service.get_products(&[]).await.is_empty());
    assert!(service.get_product_releases(&[]).await.is_empty());
    assert!(service.get_component_releases(&[]).await.is_empty());
    assert!(service.get_latest_artifacts(&[]).await.is_empty());
    assert_eq!(requests(&server).await, 0);
}

#[tokio::test]
async fn every_bulk_helper_calls_its_endpoint_in_order() {
    let server = MockServer::start().await;
    for (index, id) in IDS[..2].iter().enumerate() {
        let delay = if index == 0 { 150 } else { 0 };
        mount_json(
            &server,
            format!("/v1.0.0/productRelease/{id}"),
            product_release(id),
            delay,
        )
        .await;
        mount_json(
            &server,
            format!("/v1.0.0/componentRelease/{id}"),
            component_release(id),
            delay,
        )
        .await;
        mount_json(
            &server,
            format!("/v1.0.0/artifact/{id}/latest"),
            artifact(id),
            delay,
        )
        .await;
    }
    let service = service(&server);

    let ids: Vec<_> = IDS[..2]
        .iter()
        .map(|id| ProductReleaseId::parse(id).unwrap())
        .collect();
    let got: Vec<_> = service
        .get_product_releases(&ids)
        .await
        .into_iter()
        .map(|r| r.unwrap().release.uuid.to_string())
        .collect();
    assert_eq!(got, IDS[..2]);

    let ids: Vec<_> = IDS[..2]
        .iter()
        .map(|id| ComponentReleaseId::parse(id).unwrap())
        .collect();
    let got: Vec<_> = service
        .get_component_releases(&ids)
        .await
        .into_iter()
        .map(|r| r.unwrap().release.uuid.to_string())
        .collect();
    assert_eq!(got, IDS[..2]);

    let ids: Vec<_> = IDS[..2]
        .iter()
        .map(|id| ArtifactId::parse(id).unwrap())
        .collect();
    let got: Vec<_> = service
        .get_latest_artifacts(&ids)
        .await
        .into_iter()
        .map(|r| r.unwrap().uuid.to_string())
        .collect();
    assert_eq!(got, IDS[..2]);
}
