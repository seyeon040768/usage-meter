//! Small blocking HTTP helper shared by the providers.

use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(15);

/// `User-Agent` for the services that accept our own name.
pub const USER_AGENT: &str = concat!("usage-meter/", env!("CARGO_PKG_VERSION"));

/// A failed request. Carries no URL, header or body, so it is safe to log and display.
#[derive(Debug)]
pub enum HttpError {
    Status(u16),
    Transport,
}

impl HttpError {
    pub fn reason(&self) -> String {
        match self {
            HttpError::Status(code) => format!("HTTP {code}"),
            HttpError::Transport => "네트워크 오류".into(),
        }
    }
}

impl From<ureq::Error> for HttpError {
    fn from(error: ureq::Error) -> Self {
        match error {
            ureq::Error::StatusCode(code) => HttpError::Status(code),
            _ => HttpError::Transport,
        }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .build()
        .into()
}

pub fn get(url: &str, headers: &[(&str, &str)]) -> Result<String, HttpError> {
    let mut request = agent().get(url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    Ok(request.call()?.body_mut().read_to_string()?)
}

pub fn post(url: &str, headers: &[(&str, &str)], body: &str) -> Result<String, HttpError> {
    let mut request = agent().post(url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    Ok(request.send(body)?.body_mut().read_to_string()?)
}
