//! `Client::connect_well_known`: a TEA API reached from a domain's
//! `.well-known/tea` document, without a TEI.
//!
//! These tests use a local mock. They do not contact a public TEA server.

use std::time::Duration;

use libtea_client::{ApiKey, Client, ClientError, Limits};
use libtea_core::DestinationPolicy;
use url::Url;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PRODUCTS_PAGE: &str = r#"{"hasNext":false,"results":[{"uuid":"2ff3ae7c-8eab-4e0b-9b8b-1a0c4c4c1c2d","name":"Widget","identifiers":[{"idType":"PURL","idValue":"pkg:generic/widget@1"}]}]}"#;

fn limits() -> Limits {
    Limits::default()
        .with_initial_backoff(Duration::ZERO)
        .with_max_retries(0)
        .with_request_timeout(Duration::from_secs(5))
        .with_connect_timeout(Duration::from_secs(2))
}

fn allow(server: &MockServer) -> DestinationPolicy {
    DestinationPolicy::allow_origin(&Url::parse(&server.uri()).unwrap()).unwrap()
}

fn well_known_url(server: &MockServer) -> Url {
    Url::parse(&format!("{}/.well-known/tea", server.uri())).unwrap()
}

/// An `http://127.0.0.1:<port>` origin where nothing listens.
fn closed_origin() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    format!("http://127.0.0.1:{port}")
}

fn client(server: &MockServer) -> Client {
    Client::builder()
        .limits(limits())
        .destination_policy(allow(server))
        .well_known_fetch_url(well_known_url(server))
        .build()
        .unwrap()
}

/// Serve a well-known document whose endpoints are `(root path, versions, priority)`
/// on `server`.
async fn mount_well_known(server: &MockServer, endpoints: &[(&str, &[&str], f64)]) {
    let endpoints: Vec<_> = endpoints
        .iter()
        .map(|(root, versions, priority)| {
            serde_json::json!({
                "url": format!("{}{root}", server.uri()),
                "versions": versions,
                "priority": priority,
            })
        })
        .collect();
    Mock::given(method("GET"))
        .and(path("/.well-known/tea"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "schemaVersion": 1,
            "endpoints": endpoints,
        })))
        .expect(1)
        .mount(server)
        .await;
}

/// Answer the probe of the base at `root` with `response`, `expected` times.
async fn mount_probe(server: &MockServer, root: &str, response: ResponseTemplate, expected: u64) {
    Mock::given(method("GET"))
        .and(path(format!("{root}/v1.0.0/products")))
        .and(query_param("pageSize", "1"))
        .respond_with(response)
        .expect(expected)
        .mount(server)
        .await;
}

fn products_page() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(PRODUCTS_PAGE, "application/json")
}

fn tea_error(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status)
        .set_body_raw(format!(r#"{{"error":"{code}"}}"#), "application/json")
}

#[tokio::test]
async fn returns_the_service_that_answers_the_probe() {
    let server = MockServer::start().await;
    mount_well_known(&server, &[("/api", &["1.0.0"], 1.0)]).await;
    mount_probe(&server, "/api", products_page(), 1).await;
    let service = client(&server)
        .connect_well_known("example.com")
        .await
        .unwrap();
    assert_eq!(service.root(), format!("{}/api", server.uri()));
    assert_eq!(service.api_version(), "1.0.0");
}

#[tokio::test]
async fn an_empty_product_page_is_an_answer() {
    let server = MockServer::start().await;
    mount_well_known(&server, &[("/api", &["1.0.0"], 1.0)]).await;
    mount_probe(
        &server,
        "/api",
        ResponseTemplate::new(200)
            .set_body_raw(r#"{"hasNext":false,"results":[]}"#, "application/json"),
        1,
    )
    .await;
    let service = client(&server)
        .connect_well_known("example.com")
        .await
        .unwrap();
    assert_eq!(service.root(), format!("{}/api", server.uri()));
}

#[tokio::test]
async fn fails_over_in_priority_order() {
    let server = MockServer::start().await;
    // Document order differs from priority order on purpose.
    mount_well_known(
        &server,
        &[
            ("/low", &["1.0.0"], 0.1),
            ("/high", &["1.0.0"], 1.0),
            ("/middle", &["1.0.0"], 0.5),
        ],
    )
    .await;
    mount_probe(&server, "/high", ResponseTemplate::new(500), 1).await;
    mount_probe(&server, "/middle", products_page(), 1).await;
    mount_probe(&server, "/low", products_page(), 0).await;
    let service = client(&server)
        .connect_well_known("example.com")
        .await
        .unwrap();
    assert_eq!(service.root(), format!("{}/middle", server.uri()));
}

#[tokio::test]
async fn a_higher_version_is_tried_before_a_higher_priority() {
    let server = MockServer::start().await;
    mount_well_known(
        &server,
        &[
            ("/old", &["1.0.0"], 1.0),
            ("/new", &["1.0.0", "1.1.0"], 0.1),
        ],
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/new/v1.1.0/products"))
        .and(query_param("pageSize", "1"))
        .respond_with(products_page())
        .expect(1)
        .mount(&server)
        .await;
    mount_probe(&server, "/old", products_page(), 0).await;
    let client = Client::builder()
        .limits(limits())
        .destination_policy(allow(&server))
        .well_known_fetch_url(well_known_url(&server))
        .supported_versions(libtea_core::SupportedApi::from_versions(["1.0.0", "1.1.0"]).unwrap())
        .build()
        .unwrap();
    let service = client.connect_well_known("example.com").await.unwrap();
    assert_eq!(service.root(), format!("{}/new", server.uri()));
    assert_eq!(service.api_version(), "1.1.0");
}

#[tokio::test]
async fn a_page_that_is_not_tea_json_fails_over() {
    let server = MockServer::start().await;
    mount_well_known(
        &server,
        &[("/spa", &["1.0.0"], 1.0), ("/api", &["1.0.0"], 0.5)],
    )
    .await;
    // A catch-all route that answers every path with HTML is not a TEA API.
    mount_probe(
        &server,
        "/spa",
        ResponseTemplate::new(200).set_body_raw("<html></html>", "text/html"),
        1,
    )
    .await;
    mount_probe(&server, "/api", products_page(), 1).await;
    let service = client(&server)
        .connect_well_known("example.com")
        .await
        .unwrap();
    assert_eq!(service.root(), format!("{}/api", server.uri()));
}

#[tokio::test]
async fn no_supported_version_is_an_error_without_a_probe() {
    let server = MockServer::start().await;
    mount_well_known(&server, &[("/api", &["2.0.0"], 1.0)]).await;
    mount_probe(&server, "/api", products_page(), 0).await;
    Mock::given(method("GET"))
        .and(path("/api/v2.0.0/products"))
        .respond_with(products_page())
        .expect(0)
        .mount(&server)
        .await;
    let error = client(&server)
        .connect_well_known("example.com")
        .await
        .err()
        .expect("connect_well_known should fail");
    assert!(matches!(error, ClientError::Model(_)), "{error:?}");
}

#[tokio::test]
async fn a_tea_404_is_an_answer_and_does_not_fail_over() {
    let server = MockServer::start().await;
    mount_well_known(
        &server,
        &[("/first", &["1.0.0"], 1.0), ("/second", &["1.0.0"], 0.5)],
    )
    .await;
    mount_probe(&server, "/first", tea_error(404, "OBJECT_UNKNOWN"), 1).await;
    mount_probe(&server, "/second", products_page(), 0).await;
    let service = client(&server)
        .connect_well_known("example.com")
        .await
        .unwrap();
    assert_eq!(service.root(), format!("{}/first", server.uri()));
}

#[tokio::test]
async fn a_404_that_is_not_a_tea_error_fails_over() {
    let server = MockServer::start().await;
    mount_well_known(
        &server,
        &[("/first", &["1.0.0"], 1.0), ("/second", &["1.0.0"], 0.5)],
    )
    .await;
    mount_probe(
        &server,
        "/first",
        ResponseTemplate::new(404).set_body_raw("not found", "text/plain"),
        1,
    )
    .await;
    mount_probe(&server, "/second", products_page(), 1).await;
    let service = client(&server)
        .connect_well_known("example.com")
        .await
        .unwrap();
    assert_eq!(service.root(), format!("{}/second", server.uri()));
}

#[tokio::test]
async fn unauthorized_and_forbidden_mean_the_server_is_there() {
    for (status, challenge) in [(401, Some("Bearer")), (401, None), (403, None)] {
        let server = MockServer::start().await;
        mount_well_known(
            &server,
            &[("/first", &["1.0.0"], 1.0), ("/second", &["1.0.0"], 0.5)],
        )
        .await;
        let mut response = tea_error(status, "UNAUTHORIZED");
        if let Some(challenge) = challenge {
            response = response.insert_header("WWW-Authenticate", challenge);
        }
        mount_probe(&server, "/first", response, 1).await;
        mount_probe(&server, "/second", products_page(), 0).await;
        let service = client(&server)
            .connect_well_known("example.com")
            .await
            .unwrap();
        assert_eq!(
            service.root(),
            format!("{}/first", server.uri()),
            "{status}"
        );
    }
}

#[tokio::test]
async fn the_key_is_not_sent_to_a_candidate_unless_discovered_credentials_are_allowed() {
    let server = MockServer::start().await;
    mount_well_known(&server, &[("/api", &["1.0.0"], 1.0)]).await;
    mount_probe(
        &server,
        "/api",
        ResponseTemplate::new(401).insert_header("WWW-Authenticate", "Bearer"),
        1,
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/api/v1.0.0/token"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let client = Client::builder()
        .limits(limits())
        .destination_policy(allow(&server))
        .well_known_fetch_url(well_known_url(&server))
        .api_key(ApiKey::new("id", "secret"))
        .build()
        .unwrap();
    let service = client.connect_well_known("example.com").await.unwrap();
    assert_eq!(service.root(), format!("{}/api", server.uri()));
}

#[tokio::test]
async fn a_rejected_api_key_is_returned_and_does_not_fail_over() {
    let server = MockServer::start().await;
    mount_well_known(
        &server,
        &[("/first", &["1.0.0"], 1.0), ("/second", &["1.0.0"], 0.5)],
    )
    .await;
    mount_probe(
        &server,
        "/first",
        ResponseTemplate::new(401).insert_header("WWW-Authenticate", "Bearer"),
        1,
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/first/v1.0.0/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_raw(r#"{"error":"invalid_client"}"#, "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    mount_probe(&server, "/second", products_page(), 0).await;
    let client = Client::builder()
        .limits(limits())
        .destination_policy(allow(&server))
        .well_known_fetch_url(well_known_url(&server))
        .api_key(ApiKey::new("id", "secret"))
        .allow_discovered_credentials(true)
        .build()
        .unwrap();
    let error = client
        .connect_well_known("example.com")
        .await
        .err()
        .expect("connect_well_known should fail");
    assert!(matches!(error, ClientError::Token { .. }), "{error:?}");
}

#[tokio::test]
async fn the_well_known_url_is_checked_by_the_destination_policy() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/tea"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    // The default policy refuses `http` and loopback addresses.
    let client = Client::builder()
        .limits(limits())
        .well_known_fetch_url(well_known_url(&server))
        .build()
        .unwrap();
    let error = client
        .connect_well_known("example.com")
        .await
        .err()
        .expect("connect_well_known should fail");
    assert!(matches!(error, ClientError::Policy(_)), "{error:?}");
}

#[tokio::test]
async fn a_candidate_refused_by_the_destination_policy_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/.well-known/tea"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "schemaVersion": 1,
            "endpoints": [{"url": "http://169.254.169.254", "versions": ["1.0.0"]}],
        })))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .connect_well_known("example.com")
        .await
        .err()
        .expect("connect_well_known should fail");
    assert!(matches!(error, ClientError::Policy(_)), "{error:?}");
}

#[tokio::test]
async fn attempts_are_bounded_by_the_discovery_limit() {
    let server = MockServer::start().await;
    mount_well_known(
        &server,
        &[
            ("/first", &["1.0.0"], 1.0),
            ("/second", &["1.0.0"], 0.5),
            ("/third", &["1.0.0"], 0.1),
        ],
    )
    .await;
    mount_probe(&server, "/first", ResponseTemplate::new(502), 1).await;
    mount_probe(&server, "/second", ResponseTemplate::new(502), 1).await;
    mount_probe(&server, "/third", products_page(), 0).await;
    let client = Client::builder()
        .limits(limits().with_max_discovery_attempts(3))
        .destination_policy(allow(&server))
        .well_known_fetch_url(well_known_url(&server))
        .build()
        .unwrap();
    let error = client
        .connect_well_known("example.com")
        .await
        .err()
        .expect("connect_well_known should fail");
    assert!(
        matches!(
            error,
            ClientError::DiscoveryFailed {
                stage: "api",
                attempts: 3,
                ..
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn when_every_candidate_fails_the_last_error_is_returned() {
    let server = MockServer::start().await;
    mount_well_known(
        &server,
        &[("/first", &["1.0.0"], 1.0), ("/second", &["1.0.0"], 0.5)],
    )
    .await;
    mount_probe(&server, "/first", ResponseTemplate::new(500), 1).await;
    mount_probe(&server, "/second", ResponseTemplate::new(502), 1).await;
    let error = client(&server)
        .connect_well_known("example.com")
        .await
        .err()
        .expect("connect_well_known should fail");
    assert!(
        matches!(error, ClientError::Api { status: 502, .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn an_unreachable_candidate_fails_over() {
    let server = MockServer::start().await;
    let closed_uri = closed_origin();
    Mock::given(method("GET"))
        .and(path("/.well-known/tea"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "schemaVersion": 1,
            "endpoints": [
                {"url": closed_uri, "versions": ["1.0.0"], "priority": 1},
                {"url": format!("{}/api", server.uri()), "versions": ["1.0.0"], "priority": 0.5}
            ],
        })))
        .expect(1)
        .mount(&server)
        .await;
    mount_probe(&server, "/api", products_page(), 1).await;
    let policy = allow(&server)
        .and_allow(&Url::parse(&closed_uri).unwrap())
        .unwrap();
    let client = Client::builder()
        .limits(limits())
        .destination_policy(policy)
        .well_known_fetch_url(well_known_url(&server))
        .build()
        .unwrap();
    let service = client.connect_well_known("example.com").await.unwrap();
    assert_eq!(service.root(), format!("{}/api", server.uri()));
}

#[tokio::test]
async fn a_well_known_document_that_cannot_be_fetched_fails_the_well_known_stage() {
    let closed = Url::parse(&closed_origin()).unwrap();
    let policy = DestinationPolicy::allow_origin(&closed).unwrap();
    let url = closed.join("/.well-known/tea").unwrap();
    let client = Client::builder()
        .limits(limits())
        .destination_policy(policy)
        .well_known_fetch_url(url)
        .build()
        .unwrap();
    let error = client
        .connect_well_known("example.com")
        .await
        .err()
        .expect("connect_well_known should fail");
    assert!(
        matches!(
            error,
            ClientError::DiscoveryFailed {
                stage: "well-known",
                attempts: 1,
                ..
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_domain_that_is_not_a_tei_domain_is_rejected_before_any_request() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let client = client(&server);
    for domain in [
        "",
        "example.com.",
        ".example.com",
        "example.com:8443",
        "user@example.com",
        "example.com/path",
        "exa mple.com",
        "-example.com",
        "https://example.com",
    ] {
        let error = client
            .connect_well_known(domain)
            .await
            .err()
            .expect("connect_well_known should fail");
        assert!(
            matches!(error, ClientError::Model(_)),
            "{domain}: {error:?}"
        );
    }
}

#[tokio::test]
async fn the_returned_service_does_not_authorize_discovered_credentials() {
    let server = MockServer::start().await;
    mount_well_known(&server, &[("/api", &["1.0.0"], 1.0)]).await;
    mount_probe(
        &server,
        "/api",
        ResponseTemplate::new(401).insert_header("WWW-Authenticate", "Bearer"),
        2,
    )
    .await;
    Mock::given(method("POST"))
        .and(path("/api/v1.0.0/token"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_raw(r#"{"error":"invalid_client"}"#, "application/json"),
        )
        .mount(&server)
        .await;
    let client = Client::builder()
        .limits(limits())
        .destination_policy(allow(&server))
        .well_known_fetch_url(well_known_url(&server))
        .api_key(ApiKey::new("id", "review-secret"))
        .build()
        .unwrap();
    let service = client.connect_well_known("example.com").await.unwrap();
    let mut query = libtea_core::ListParams::default();
    query.page_size = Some(1);
    let _ = service.query_products(&query).await;
    let requests = server.received_requests().await.unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.method.as_str() == "POST")
            .count(),
        0,
        "returned discovered service sent the API key without opt-in"
    );
}
