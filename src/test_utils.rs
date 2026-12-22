//! Helpers shared by the unit tests.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Arc,
    thread,
};

use matrix_sdk::{Client, SessionMeta, SessionTokens, authentication::matrix::MatrixSession};
use ruma::{owned_device_id, owned_user_id};
use serde_json::Value as JsonValue;

/// A request received by a [`MockHomeserver`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MockRequest {
    /// The HTTP method.
    pub(crate) method: String,
    /// The path and query.
    pub(crate) target: String,
    /// The JSON body, or `null` if there is none.
    pub(crate) body: JsonValue,
}

/// The function that computes the HTTP status and JSON body to answer a
/// request with.
type Responder = dyn Fn(MockRequest) -> (u16, JsonValue) + Send + Sync;

/// A minimal homeserver on a local port, to check the requests that we send.
pub(crate) struct MockHomeserver {
    /// The base URL of the homeserver.
    url: String,
}

impl MockHomeserver {
    /// Start a homeserver that answers requests with the given function.
    ///
    /// It runs until the end of the process.
    pub(crate) fn start(
        respond: impl Fn(MockRequest) -> (u16, JsonValue) + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("binding a local port should work");
        let address = listener
            .local_addr()
            .expect("bound listener should have an address");
        let respond: Arc<Responder> = Arc::new(respond);

        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let respond = respond.clone();
                thread::spawn(move || Self::handle_connection(stream, &*respond));
            }
        });

        Self {
            url: format!("http://{address}"),
        }
    }

    /// Answer the single request of the given connection.
    fn handle_connection(mut stream: TcpStream, respond: &Responder) {
        let Some(request) = Self::read_request(&stream) else {
            // The client closed the connection without using it.
            return;
        };

        let (status, body) = respond(request);
        let body = body.to_string();

        write!(
            stream,
            "HTTP/1.1 {status} Mock\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\r\n\
             {body}",
            body.len()
        )
        .expect("writing the response should work");
    }

    /// Read a request from the given connection.
    fn read_request(stream: &TcpStream) -> Option<MockRequest> {
        let mut reader = BufReader::new(stream);

        let mut request_line = String::new();
        reader.read_line(&mut request_line).ok()?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next()?.to_owned();
        let target = parts.next()?.to_owned();

        let mut content_length = 0;
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).ok()?;

            let Some((name, value)) = header.trim_end().split_once(':') else {
                // This is the empty line after the headers.
                break;
            };
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().ok()?;
            }
        }

        let mut body = vec![0; content_length];
        reader.read_exact(&mut body).ok()?;

        Some(MockRequest {
            method,
            target,
            body: serde_json::from_slice(&body).unwrap_or_default(),
        })
    }

    /// Construct a client that is logged in to this homeserver.
    pub(crate) async fn logged_in_client(&self) -> Client {
        let client = Client::builder()
            .homeserver_url(&self.url)
            .build()
            .await
            .expect("building the client should work");

        let session = MatrixSession {
            meta: SessionMeta {
                user_id: owned_user_id!("@alice:localhost"),
                device_id: owned_device_id!("DEVICE"),
            },
            tokens: SessionTokens {
                access_token: "access_token".to_owned(),
                refresh_token: None,
            },
        };
        client
            .restore_session(session)
            .await
            .expect("restoring the session should work");

        client
    }
}
