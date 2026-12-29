//! HTTP for every integration, over NSH's `fetch`: the platform's network
//! stack on desktop and the browser's on the web (which applies CORS: the
//! API must allow the page's origin).

use std::{rc::Rc, time::Duration};

use nsh_core::{platform::HttpRequest, prelude::*};
use serde::{Serialize, de::DeserializeOwned};

use super::{
    error::{ApiError, HTTP_ERROR},
    line::Line,
    task::deadline,
};

/// Reads an API's error body: given the status and the raw body, its
/// `(code, message)` when the body is one of the API's error replies.
pub type ErrorDecoder = fn(status: u16, body: &[u8]) -> Option<(String, String)>;

/// How a client talks to its API.
#[derive(Clone)]
pub struct HttpOptions {
    /// The deadline for a whole request, headers and body, unless the
    /// request sets its own.
    pub timeout: Duration,
    /// Sent with every request (an API key, a client id).
    pub headers: Vec<(String, String)>,
    /// Recognizes the API's error replies; see [`ErrorDecoder`].
    pub decode_error: ErrorDecoder,
    /// What the requests that can wait go out by
    /// ([`Request::can_wait`]).
    pub line: Line,
}

impl Default for HttpOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
            headers: Vec::new(),
            decode_error: |_, _| None,
            line: Line::default(),
        }
    }
}

/// One request to a client's API.
#[derive(Clone, Debug)]
pub struct Request {
    method: &'static str,
    path: String,
    /// The body, and the content type it is sent as.
    body: Option<(&'static str, Vec<u8>)>,
    /// Sent with this request alone, after the client's own.
    headers: Vec<(String, String)>,
    timeout: Option<Duration>,
    /// How much later than it was asked for it takes its place among those
    /// that wait; `None`: it goes at once.
    waits: Option<Duration>,
}

impl Request {
    /// A `GET` of `path` (from `/`, under the client's origin).
    pub fn get(path: impl Into<String>) -> Self {
        Self::bare("GET", path)
    }

    /// A `POST` to `path` that says all there is to say: it has no body.
    pub fn post(path: impl Into<String>) -> Self {
        Self::bare("POST", path)
    }

    /// A `DELETE` of `path`.
    pub fn delete(path: impl Into<String>) -> Self {
        Self::bare("DELETE", path)
    }

    fn bare(method: &'static str, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            body: None,
            headers: Vec::new(),
            timeout: None,
            waits: None,
        }
    }

    /// A `POST` of `body` as JSON.
    pub fn post_json(
        path: impl Into<String>,
        body: &(impl Serialize + ?Sized),
    ) -> Result<Self, ApiError> {
        let body = serde_json::to_vec(body)
            .map_err(|error| ApiError::invalid_request(format!("unserializable body: {error}")))?;
        Ok(Self {
            method: "POST",
            path: path.into(),
            body: Some(("application/json", body)),
            headers: Vec::new(),
            timeout: None,
            waits: None,
        })
    }

    /// A `POST` of `fields` as a form (`application/x-www-form-urlencoded`),
    /// each name and value percent-encoded.
    pub fn post_form<'a>(
        path: impl Into<String>,
        fields: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        Self {
            method: "POST",
            path: path.into(),
            body: Some(("application/x-www-form-urlencoded", body.into_bytes())),
            headers: Vec::new(),
            timeout: None,
            waits: None,
        }
    }

    /// Sends `name: value` with this request (what authorizes it alone).
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Overrides the client's deadline for this request.
    #[must_use]
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// It is polled for a widget to have, not for somebody who waits: it goes
    /// out once the line has room ([`Line`]), in the order of those that
    /// wait, `behind` later than it was asked for. Its deadline counts from
    /// when it goes.
    #[must_use]
    pub fn can_wait(mut self, behind: Duration) -> Self {
        self.waits = Some(behind);
        self
    }
}

/// A JSON client for one API origin. Cloning is cheap and shares it.
#[derive(Clone)]
pub struct HttpClient(Rc<Inner>);

struct Inner {
    /// `scheme://host[:port]`, without a trailing slash.
    origin: String,
    options: HttpOptions,
}

impl HttpClient {
    /// A client for the API at `base`. Only its scheme, host and port are
    /// kept; each request names its whole path.
    pub fn new(base: &str, options: HttpOptions) -> Result<Self, ApiError> {
        let url = url::Url::parse(base).map_err(|error| {
            ApiError::invalid_request(format!("invalid API URL `{base}`: {error}"))
        })?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(ApiError::invalid_request(format!(
                "API URL `{base}` is not an http(s) origin"
            )));
        }
        let origin = url.origin().ascii_serialization();
        Ok(Self(Rc::new(Inner { origin, options })))
    }

    /// `scheme://host[:port]`.
    pub fn origin(&self) -> &str {
        &self.0.origin
    }

    /// `GET`s `path` and decodes the JSON reply.
    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        self.send(Request::get(path)).await
    }

    /// `POST`s `body` as JSON to `path` and decodes the JSON reply.
    pub async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &(impl Serialize + ?Sized),
    ) -> Result<T, ApiError> {
        self.send(Request::post_json(path, body)?).await
    }

    /// Sends `request` and decodes the JSON reply into `T`.
    ///
    /// A success status whose body does not decode is `INVALID_RESPONSE`,
    /// unless the API's [`ErrorDecoder`] recognizes it as an error reply.
    /// An error status is the API's own code and message when the decoder
    /// reads them, else `HTTP_ERROR`. Dropping the future abandons the
    /// request.
    pub async fn send<T: DeserializeOwned>(&self, request: Request) -> Result<T, ApiError> {
        let (status, body) = self.exchange(request).await?;
        serde_json::from_slice(&body).map_err(|error| {
            match (self.0.options.decode_error)(status, &body) {
                Some((code, message)) => ApiError::api(Some(status), code, message),
                None => ApiError {
                    status: Some(status),
                    ..ApiError::invalid_response(format!("unexpected reply: {error}"))
                },
            }
        })
    }

    /// [`Self::send`] for a request whose success says it all: what the reply
    /// holds, if anything (a `204` has no body), is not read.
    pub async fn send_unread(&self, request: Request) -> Result<(), ApiError> {
        self.exchange(request).await.map(|_| ())
    }

    /// Sends `request`: a success's status and body, or the error it failed
    /// with.
    async fn exchange(&self, request: Request) -> Result<(u16, Vec<u8>), ApiError> {
        let Inner { origin, options } = &*self.0;
        if !request.path.starts_with('/') {
            return Err(ApiError::invalid_request(format!(
                "request path `{}` must start with `/`",
                request.path
            )));
        }
        let mut http = HttpRequest::new(request.method, format!("{origin}{}", request.path))
            .header("accept", "application/json");
        for (name, value) in options.headers.iter().cloned().chain(request.headers) {
            http = http.header(name, value);
        }
        if let Some((content_type, body)) = request.body {
            http = http.header("content-type", content_type).body(body);
        }

        let limit = request.timeout.unwrap_or(options.timeout);
        let out = match request.waits {
            Some(behind) => options.line.enter(behind).await,
            None => options.line.go(),
        };
        let response = match deadline(limit, fetch(http)).await {
            None => {
                out.ran_out();
                return Err(ApiError::timeout(limit));
            }
            Some(Err(error)) => return Err(ApiError::network(error)),
            Some(Ok(response)) => response,
        };
        out.answered(limit);
        let status = response.status();

        if response.ok() {
            return Ok((status, response.body));
        }
        let retry_after = response
            .header("retry-after")
            .and_then(|seconds| seconds.trim().parse().ok())
            .map(Duration::from_secs);
        let (code, message) = (options.decode_error)(status, &response.body).unwrap_or_else(|| {
            let text = format!("HTTP {status} {}", response.head.status_text);
            (HTTP_ERROR.to_owned(), text.trim().to_owned())
        });
        Err(ApiError {
            retry_after,
            ..ApiError::api(Some(status), code, message)
        })
    }
}
