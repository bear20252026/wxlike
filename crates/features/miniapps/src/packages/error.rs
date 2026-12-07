//! Error surface for package, trust and install operations.
//!
//! Variants are deliberately granular: the UI/admin needs to distinguish
//! "tampered" from "outdated" from "not allowed in this channel", and a
//! single opaque string would push that decision into string matching.

#[derive(Debug, thiserror::Error)]
pub enum MiniError {
    #[error("manifest invalid: {0}")]
    BadManifest(&'static str),
    #[error("manifest JSON invalid: {0}")]
    BadJson(String),
    #[error("package signature is malformed")]
    BadSignature,
    #[error("package signature does not verify")]
    BadSigning,
    #[error("publisher certificate is not trusted")]
    UntrustedPublisher,
    #[error("publisher certificate is outside its validity window")]
    CertExpired,
    #[error("publisher key or publisher is revoked")]
    Revoked,
    #[error("manifest publisher does not match the signing certificate")]
    PublisherMismatch,
    #[error("package is not valid: {0}")]
    BadPackage(String),
    #[error("resource {0:?} is declared but missing")]
    MissingResource(String),
    #[error("resource {0:?} is present but not declared")]
    ExtraResource(String),
    #[error("resource {0:?} is reserved for installer metadata")]
    ReservedResource(String),
    #[error("resource {0:?} digest mismatch")]
    DigestMismatch(String),
    #[error("resource {0:?} unpacks to {1} bytes, over the {2} byte per-file limit")]
    ResourceTooLarge(String, usize, usize),
    #[error("package unpacks to {0} bytes, over the {1} byte package limit")]
    PackageTooLarge(usize, usize),
    #[error("package {0:?} version {1} is below the installed watermark {2}")]
    Downgrade(String, String, String),
    #[error("package {0:?} version {1} conflicts with the installed digest")]
    VersionConflict(String, String),
    #[error("package channel {0} cannot be installed into a {1} root")]
    WrongChannel(String, String),
    #[error("package needs host >= {0}, running {1}")]
    HostTooOld(String, String),
    #[error("app {0:?} is not installed")]
    NotInstalled(String),
    #[error("injected fault at {0:?}")]
    InjectedFault(&'static str),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("package codec error: {0}")]
    Codec(String),
    /// No publisher trust root is configured in this build. Verification is
    /// explicitly unavailable (core code NOT_IMPLEMENTED) and must never
    /// default to "allow": an unsigned/untrusted package cannot be installed.
    #[error("未配置发布信任根：无法验证发布者签名，禁止默认放行")]
    TrustRootNotConfigured,
}

pub type Result<T> = std::result::Result<T, MiniError>;

impl MiniError {
    /// Stable machine code for the host bridge response. The desktop core
    /// maps `NOT_IMPLEMENTED` to its own error enum; package-level failures
    /// use the mini-catalog/mini-host `x-errors` vocabulary.
    pub fn code(&self) -> &'static str {
        match self {
            MiniError::TrustRootNotConfigured => "NOT_IMPLEMENTED",
            MiniError::NotInstalled(_) => "not_installed",
            MiniError::Downgrade(..)
            | MiniError::VersionConflict(..)
            | MiniError::WrongChannel(..)
            | MiniError::HostTooOld(_, _) => "package",
            MiniError::Io(_) | MiniError::Codec(_) | MiniError::InjectedFault(_) => "host",
            _ => "package",
        }
    }

    /// Human-readable, user-facing Chinese message. The `thiserror` Display
    /// already carries the exact reason; this helper keeps the bridge mapping
    /// explicit and avoids leaking internal paths.
    pub fn user_message(&self) -> String {
        self.to_string()
    }
}

impl From<anyhow::Error> for MiniError {
    fn from(err: anyhow::Error) -> Self {
        MiniError::BadPackage(format!("{err:#}"))
    }
}

impl From<serde_json::Error> for MiniError {
    fn from(err: serde_json::Error) -> Self {
        MiniError::BadJson(err.to_string())
    }
}
