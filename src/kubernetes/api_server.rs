use std::time::Duration;

use http::{Method, Request, Response, StatusCode};
use kube::{Client, client::Body};
use serde::Serialize;
use serde_json::{Value, json};
use tower_test::mock::{Handle, SendResponse};

/// How long to wait for a request the test expects before failing.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// A Kubernetes API server for tests that answers each request in the order
/// the test expects, failing the test on any other request.
pub(crate) struct ApiServer {
    handle: Handle<Request<Body>, Response<Body>>,
}

impl ApiServer {
    /// Returns a client whose requests go to the new server.
    pub(crate) fn new() -> (Client, Self) {
        let (service, handle) = tower_test::mock::pair();
        (Client::new(service, "default"), Self { handle })
    }

    /// Receives the next `count` requests, which the client sends at the
    /// same time in no fixed order, for `answer` to answer in any order, and
    /// fails the test if it leaves one unanswered.
    pub(crate) async fn concurrent<T>(
        &mut self,
        count: usize,
        answer: impl FnOnce(&mut Concurrent) -> T,
    ) -> T {
        let mut concurrent = Concurrent {
            requests: Vec::with_capacity(count),
        };
        for _ in 0..count {
            concurrent
                .requests
                .push(self.receive(&format!("{count} concurrent requests")).await);
        }

        let answered = answer(&mut concurrent);

        assert!(
            concurrent.requests.is_empty(),
            "unanswered concurrent requests: {:?}",
            concurrent.received()
        );

        answered
    }

    /// Answers the next request with its own body, as the API server does
    /// for a create or a patch, and returns that body.
    pub(crate) async fn echo(&mut self, method: Method, uri: &str) -> Value {
        let (body, send) = self.next(method, uri).await;
        respond(send, StatusCode::OK, &body);
        body
    }

    /// Answers the next request, an apply, with its own body and `status`, and
    /// returns that body.
    pub(crate) async fn echo_with_status(&mut self, uri: &str, status: Value) -> Value {
        let (body, send) = self.next(Method::PATCH, uri).await;
        let body = with_status(body, status);
        respond(send, StatusCode::OK, &body);
        body
    }

    /// Answers the next request with an API error, and returns its body.
    pub(crate) async fn error(&mut self, method: Method, uri: &str, status: StatusCode) -> Value {
        let (body, send) = self.next(method, uri).await;
        respond(send, status, &failure(status));
        body
    }

    /// Answers the next request, a list, with `items`, and returns the
    /// request's body.
    pub(crate) async fn list(&mut self, uri: &str, items: &[&Value]) -> Value {
        self.ok(Method::GET, uri, &json!({ "items": items, "metadata": {} }))
            .await
    }

    /// Fails the test if another request arrives, so an unexpected request
    /// fails it instead of waiting for an answer.
    pub(crate) async fn no_more_requests(&mut self) {
        if let Ok(Some((request, _))) =
            tokio::time::timeout(Duration::from_millis(100), self.handle.next_request()).await
        {
            panic!("unexpected request: {} {}", request.method(), request.uri());
        }
    }

    /// Answers the next request with the API error for a missing resource
    /// called `name`, and returns its body.
    pub(crate) async fn not_found(&mut self, method: Method, uri: &str, name: &str) -> Value {
        let (body, send) = self.next(method, uri).await;
        let mut answer = failure(StatusCode::NOT_FOUND);
        answer["details"] = json!({ "name": name });
        respond(send, StatusCode::NOT_FOUND, &answer);
        body
    }

    /// Answers the next request with `body`, and returns the request's body.
    pub(crate) async fn ok(&mut self, method: Method, uri: &str, body: &Value) -> Value {
        let (request, send) = self.next(method, uri).await;
        respond(send, StatusCode::OK, body);
        request
    }

    /// Answers the next request, a status patch, with `object`, as the API
    /// server answers with the whole resource, and returns the patch.
    pub(crate) async fn patch_status(&mut self, uri: &str, object: &impl Serialize) -> Value {
        self.ok(Method::PATCH, uri, &json!(object)).await
    }

    async fn next(&mut self, method: Method, uri: &str) -> (Value, SendResponse<Response<Body>>) {
        let received = self.receive(&format!("{method} {uri}")).await;

        assert_eq!(
            (&received.method, received.uri.as_str()),
            (&method, uri),
            "unexpected request"
        );

        (received.body, received.send)
    }

    async fn receive(&mut self, expected: &str) -> Received {
        let (request, send) = tokio::time::timeout(REQUEST_TIMEOUT, self.handle.next_request())
            .await
            .unwrap_or_else(|_| panic!("no request arrived, expected: {expected}"))
            .unwrap_or_else(|| panic!("client dropped, expected: {expected}"));

        let method = request.method().clone();
        let uri = request.uri().to_string();

        let body = request
            .into_body()
            .collect_bytes()
            .await
            .expect("request body to be readable");

        let body = if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).expect("request body to be JSON")
        };

        Received {
            body,
            method,
            send,
            uri,
        }
    }
}

/// Requests the client sent at the same time, answered in any order.
pub(crate) struct Concurrent {
    requests: Vec<Received>,
}

impl Concurrent {
    /// Answers the request with its own body, and returns that body.
    pub(crate) fn echo(&mut self, method: Method, uri: &str) -> Value {
        let received = self.take(method, uri);
        respond(received.send, StatusCode::OK, &received.body);
        received.body
    }

    /// Answers the request, an apply, with its own body and `status`, and
    /// returns that body.
    pub(crate) fn echo_with_status(&mut self, uri: &str, status: Value) -> Value {
        let received = self.take(Method::PATCH, uri);
        let body = with_status(received.body, status);
        respond(received.send, StatusCode::OK, &body);
        body
    }

    /// Answers the request with an API error, and returns its body.
    pub(crate) fn error(&mut self, method: Method, uri: &str, status: StatusCode) -> Value {
        let received = self.take(method, uri);
        respond(received.send, status, &failure(status));
        received.body
    }

    /// Answers the request with `body`, and returns the request's body.
    pub(crate) fn ok(&mut self, method: Method, uri: &str, body: &Value) -> Value {
        let received = self.take(method, uri);
        respond(received.send, StatusCode::OK, body);
        received.body
    }

    fn received(&self) -> Vec<String> {
        self.requests
            .iter()
            .map(|received| format!("{} {}", received.method, received.uri))
            .collect()
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "the answers take the method by value, like ApiServer's"
    )]
    fn take(&mut self, method: Method, uri: &str) -> Received {
        let Some(index) = self
            .requests
            .iter()
            .position(|received| received.method == method && received.uri == uri)
        else {
            panic!(
                "no concurrent request {method} {uri}, received: {:?}",
                self.received()
            );
        };
        self.requests.swap_remove(index)
    }
}

struct Received {
    body: Value,
    method: Method,
    send: SendResponse<Response<Body>>,
    uri: String,
}

/// Returns the status and reason of the first condition in a status patch,
/// which is the Ready condition.
pub(crate) fn ready_condition(status_patch: &Value) -> (&Value, &Value) {
    let ready = &status_patch["status"]["conditions"][0];
    (&ready["status"], &ready["reason"])
}

fn failure(status: StatusCode) -> Value {
    json!({
        "apiVersion": "v1",
        "code": status.as_u16(),
        "kind": "Status",
        "message": status.canonical_reason(),
        "metadata": {},
        "reason": status.canonical_reason(),
        "status": "Failure",
    })
}

fn respond(send: SendResponse<Response<Body>>, status: StatusCode, body: &Value) {
    send.send_response(
        Response::builder()
            .status(status)
            .body(Body::from(
                serde_json::to_vec(body).expect("response body to serialize"),
            ))
            .expect("response to build"),
    );
}

fn with_status(mut resource: Value, status: Value) -> Value {
    resource["metadata"]["generation"] = json!(1);
    resource["status"] = status;
    resource
}
