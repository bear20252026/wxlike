//! G08-01 release surface: signature verification plus install/update/rollback.
//!
//! The offline desktop build ships **without** a configured publisher trust
//! root (no real signing key or release service in this repository). The
//! verify entry is still real and fail-closed:
//!
//! * [`TrustRoot::Unconfigured`] → [`MiniError::TrustRootNotConfigured`]
//!   (core code `NOT_IMPLEMENTED`, message “未配置发布信任根”), never a
//!   default-allow; an unsigned or untrusted package cannot be installed.
//! * [`TrustRoot::Configured`] delegates to [`TrustStore`] and returns a
//!   [`ReleaseVerification`] receipt naming the root and digest.
//!
//! Install/update share the crash-safe [`Installer`] transaction (watermark,
//! staging, atomic activation, pin-based rollback); the catalog layer
//! (G08-04) adds reviewed-capability and sensitive-upgrade consent on top.

use super::error::{MiniError, Result};
use super::format::verify;
use super::install::{InstallOutcome, InstalledApp, Installer};
use super::trust::{PackageSignature, TrustStore};

/// The host's configured publisher trust root.
#[derive(Clone)]
pub enum TrustRoot {
    /// No root configured in this build: verification is explicitly
    /// unavailable. This is a refusal state, never “pass”.
    Unconfigured,
    /// A pinned offline root with enrolled publisher certificates.
    Configured(Box<TrustStore>),
}

impl TrustRoot {
    pub fn configured(store: TrustStore) -> Self {
        Self::Configured(Box::new(store))
    }

    pub fn unconfigured() -> Self {
        Self::Unconfigured
    }

    pub fn is_configured(&self) -> bool {
        matches!(self, TrustRoot::Configured(_))
    }

    /// The pinned root id when configured, else `None`.
    pub fn root_key_id(&self) -> Option<&str> {
        match self {
            TrustRoot::Configured(store) => Some(store.root_key_id()),
            TrustRoot::Unconfigured => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseStatus {
    /// Signature and publisher certificate verified against the root.
    Verified,
    /// Verification was explicitly unavailable (no trust root). This is a
    /// refusal, not a successful check.
    NotConfigured,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseVerification {
    pub app_id: String,
    pub version: String,
    pub digest: String,
    pub trust_root_id: Option<String>,
    pub status: ReleaseStatus,
    pub reason: Option<String>,
}

/// Host-facing release service. The `trust` root drives the verify entry;
/// the [`Installer`] owns the on-disk transaction and its own trust store.
pub struct ReleaseService {
    trust: TrustRoot,
    installer: Installer,
}

impl ReleaseService {
    pub fn new(trust: TrustRoot, installer: Installer) -> Self {
        Self { trust, installer }
    }

    pub fn trust_root(&self) -> &TrustRoot {
        &self.trust
    }

    pub fn installer(&self) -> &Installer {
        &self.installer
    }

    pub fn installer_mut(&mut self) -> &mut Installer {
        &mut self.installer
    }

    /// Verify a signed release blob.
    ///
    /// No configured root → [`MiniError::TrustRootNotConfigured`]
    /// (`NOT_IMPLEMENTED` / “未配置发布信任根”). The caller must treat any
    /// error as “do not install”; there is no default-allow path.
    pub fn verify(
        &self,
        blob: &[u8],
        sig: &PackageSignature,
        now: u64,
        host_version: &str,
    ) -> Result<ReleaseVerification> {
        match &self.trust {
            TrustRoot::Unconfigured => Err(MiniError::TrustRootNotConfigured),
            TrustRoot::Configured(store) => {
                let verified = verify(blob, sig, store, now, host_version)?;
                Ok(ReleaseVerification {
                    app_id: verified.manifest.app_id.clone(),
                    version: verified.manifest.version.clone(),
                    digest: verified.digest.clone(),
                    trust_root_id: Some(store.root_key_id().to_string()),
                    status: ReleaseStatus::Verified,
                    reason: None,
                })
            }
        }
    }

    /// Install a verified signed package. The installer re-verifies against
    /// its own store and applies channel/watermark/staging rules.
    pub fn install(
        &mut self,
        blob: &[u8],
        sig: &PackageSignature,
        now: u64,
    ) -> Result<InstallOutcome> {
        self.installer.install(blob, sig, now)
    }

    /// Update to a newer signed version. Semantics are identical to install:
    /// the monotonic watermark blocks downgrades, the old version stays on
    /// disk until activation succeeds, and a sensitive capability increase
    /// is gated by the catalog upgrade consent (G08-04).
    pub fn update(
        &mut self,
        blob: &[u8],
        sig: &PackageSignature,
        now: u64,
    ) -> Result<InstallOutcome> {
        self.installer.install(blob, sig, now)
    }

    /// Roll the active version back to the newest complete older build by
    /// writing an operational pin. The watermark is intentionally not
    /// lowered, so reinstalling an old signed package is still a downgrade
    /// attack; rollback only selects an already-installed build.
    pub fn rollback(&mut self, app_id: &str) -> Result<InstalledApp> {
        self.installer.rollback(app_id)
    }

    pub fn current(&self, app_id: &str) -> Result<InstalledApp> {
        self.installer.current(app_id)
    }
}

/// Convenience for the bridge action `mini.release.verify` when the host has
/// no trust root wired yet. Always returns the explicit NOT_IMPLEMENTED
/// refusal; it never fabricates a verified receipt.
pub fn verify_without_trust_root() -> Result<ReleaseVerification> {
    Err(MiniError::TrustRootNotConfigured)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconfigured_root_refuses_verification_instead_of_passing() {
        let root = TrustRoot::unconfigured();
        assert!(!root.is_configured());
        let err = verify_without_trust_root().unwrap_err();
        assert_eq!(err.code(), "NOT_IMPLEMENTED");
        assert!(err.to_string().contains("未配置发布信任根"));
    }
}
