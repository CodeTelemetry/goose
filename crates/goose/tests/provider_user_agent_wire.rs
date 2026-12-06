//! Test-only reproducer for aaif-goose/goose#13928, written for a Code Telemetry
//! grader pilot. It uses only APIs present before and after PR #14008, so the same
//! assertions run on the pre-fix revision and on the candidate.

use goose::providers::api_client::{ApiClient, AuthMethod};
use goose::providers::get_from_registry;
use reqwest::header::{HeaderMap, HeaderValue, USER_AGENT};
use wiremock::matchers::any;
use wiremock::{Mock, MockServer, ResponseTemplate};

const GOOSE_USER_AGENT: &str = concat!("goose/", env!("CARGO_PKG_VERSION"));

async fn start_registry_with_isolated_config() -> env_lock::EnvGuard<'static> {
    let root = Box::leak(Box::new(tempfile::tempdir().unwrap()));
    let guard = env_lock::lock_env([("GOOSE_PATH_ROOT", Some(root.path().to_str().unwrap()))]);
    get_from_registry("openai").await.unwrap();
    guard
}

async fn user_agent_on_the_wire(client: ApiClient, server: &MockServer) -> Option<String> {
    let response = client.response_get("models").await.unwrap();
    assert_eq!(response.status(), 200);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    requests[0]
        .headers
        .get(USER_AGENT)
        .map(|value| value.to_str().unwrap().to_string())
}

async fn mock_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(any())
        .respond_with(ResponseTemplate::new(200))
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn shared_client_sends_goose_version_user_agent_by_default() {
    let _guard = start_registry_with_isolated_config().await;
    let server = mock_server().await;
    let client = ApiClient::new_with_tls(server.uri(), AuthMethod::NoAuth, None).unwrap();

    let sent = user_agent_on_the_wire(client, &server).await;

    assert_eq!(sent.as_deref(), Some(GOOSE_USER_AGENT));
    assert_ne!(sent.as_deref(), Some("goose/0.1.0-alpha.16"));
}

#[tokio::test]
async fn provider_user_agent_overrides_default() {
    let _guard = start_registry_with_isolated_config().await;
    let server = mock_server().await;
    let client = ApiClient::new_with_tls(server.uri(), AuthMethod::NoAuth, None)
        .unwrap()
        .with_header("User-Agent", "provider-agent/9")
        .unwrap();

    let sent = user_agent_on_the_wire(client, &server).await;

    assert_eq!(sent.as_deref(), Some("provider-agent/9"));
}

#[tokio::test]
async fn custom_user_header_overrides_default() {
    let _guard = start_registry_with_isolated_config().await;
    let server = mock_server().await;
    let headers = HeaderMap::from_iter([(USER_AGENT, HeaderValue::from_static("my-app/1"))]);
    let client = ApiClient::new_with_tls(server.uri(), AuthMethod::NoAuth, None)
        .unwrap()
        .with_headers(headers)
        .unwrap();

    let sent = user_agent_on_the_wire(client, &server).await;

    assert_eq!(sent.as_deref(), Some("my-app/1"));
}
