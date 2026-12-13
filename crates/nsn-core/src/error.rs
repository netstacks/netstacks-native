//! Typed errors and their safe, actionable UI presentation.

use thiserror::Error;

/// Whether an operation changed anything before an error was reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acted {
    /// No state was changed.
    Nothing,
    /// Some state changed; the detail must explain the scope.
    Partial,
    /// The requested operation completed before a later step failed.
    Done,
}

/// Settings pages that an error action can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// General application settings.
    General,
    /// Terminal defaults.
    Terminal,
    /// Themes and appearance.
    Appearance,
    /// Keyboard bindings.
    Keyboard,
    /// Credential and controller profiles.
    Profiles,
    /// SSH jump hosts.
    JumpHosts,
    /// Port forwards.
    Tunnels,
    /// Output highlighting.
    Highlighting,
    /// Hover enrichment.
    Enrichment,
    /// Vault and security settings.
    Security,
    /// Trusted host keys.
    TrustedHosts,
    /// Recording settings.
    Recordings,
    /// Session and application logs.
    Logs,
    /// Clipboard policy.
    Clipboard,
    /// Enterprise controller profiles.
    Controllers,
    /// Assistant providers and sanitizer settings.
    Ai,
}

/// The next safe action offered to the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextAction {
    /// Retry after completing any wait or reload stated in the detail.
    ///
    /// For a revision conflict or stale resource this means reloading the
    /// resource and asking again, never resubmitting the stale request.
    Retry,
    /// Open a relevant settings page.
    OpenSettings(Page),
    /// Re-open the host-key trust decision; this never trusts implicitly.
    TrustHostKey,
    /// Sign in to the identified controller profile.
    SignIn(String),
    /// Unlock the local vault, then retry.
    UnlockVault,
}

/// An error that can be shown without exposing implementation details or secrets.
pub trait UserFacing {
    /// Short, stable UI heading.
    fn title(&self) -> &'static str;
    /// What happened and its scope, without stack traces or secret values.
    fn detail(&self) -> String;
    /// Whether anything changed before the error.
    fn acted(&self) -> Acted;
    /// The next safe action, if one exists.
    fn next(&self) -> Option<NextAction>;
    /// Stable dotted code for logs and support.
    fn code(&self) -> &'static str;
}

/// Controller API error categories that require native-client behaviour.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ControllerError {
    /// The controller has no authenticated session for this profile.
    #[error("authentication is required for controller profile {profile_id}")]
    AuthenticationRequired {
        /// Controller profile that must sign in.
        profile_id: String,
    },
    /// The controller session expired.
    #[error("the session for controller profile {profile_id} expired")]
    SessionExpired {
        /// Controller profile that must sign in again.
        profile_id: String,
    },
    /// The active session does not permit an operation.
    #[error("permission was denied for {operation}")]
    PermissionDenied {
        /// UI-safe operation name.
        operation: String,
    },
    /// The active organization changed elsewhere.
    #[error("the active organization changed for controller profile {profile_id}")]
    OrgContextChanged {
        /// Controller profile whose context changed.
        profile_id: String,
    },
    /// An optimistic revision did not match.
    #[error("{resource} changed before the requested update")]
    RevisionConflict {
        /// UI-safe resource name.
        resource: String,
    },
    /// The controller rejected a request until a retry interval elapsed.
    #[error("the request was rate limited; retry after {retry_after_seconds} seconds")]
    RateLimited {
        /// Controller-provided minimum wait in seconds.
        retry_after_seconds: u64,
    },
    /// A controller dependency is unavailable.
    #[error("the controller cannot currently serve {operation}")]
    DependencyUnavailable {
        /// UI-safe operation name.
        operation: String,
    },
    /// A resource disappeared or is no longer visible to the session.
    #[error("{resource} was not found")]
    ResourceNotFound {
        /// UI-safe resource name.
        resource: String,
    },
    /// One or more dialog fields failed validation.
    #[error("validation failed for {fields:?}")]
    ValidationFailed {
        /// Field paths only; rejected values and server-supplied messages are excluded.
        fields: Vec<String>,
    },
    /// An unrecognized controller error code.
    #[error("controller error {code} (correlation id {correlation_id})")]
    Unknown {
        /// Unknown controller code, preserved verbatim for support.
        code: String,
        /// Controller correlation identifier.
        correlation_id: String,
    },
}

impl UserFacing for ControllerError {
    fn title(&self) -> &'static str {
        match self {
            Self::AuthenticationRequired { .. } => "Sign in required",
            Self::SessionExpired { .. } => "Session expired",
            Self::PermissionDenied { .. } => "Permission denied",
            Self::OrgContextChanged { .. } => "Organization changed",
            Self::RevisionConflict { .. } => "Resource changed",
            Self::RateLimited { .. } => "Rate limited",
            Self::DependencyUnavailable { .. } => "Controller unavailable",
            Self::ResourceNotFound { .. } => "Resource not found",
            Self::ValidationFailed { .. } => "Check the entered values",
            Self::Unknown { .. } => "Controller request failed",
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::AuthenticationRequired { profile_id } => {
                format!("Sign in to controller profile {profile_id} before retrying.")
            }
            Self::SessionExpired { profile_id } => format!(
                "The session for controller profile {profile_id} expired. Its streams were closed; sign in to reconnect."
            ),
            Self::PermissionDenied { operation } => format!(
                "The active controller session does not permit {operation}. The unavailable feature has been hidden."
            ),
            Self::OrgContextChanged { profile_id } => format!(
                "The active organization changed for controller profile {profile_id}. Reloaded data and brokered terminals now use the new context."
            ),
            Self::RevisionConflict { resource } => format!(
                "{resource} changed before this update. Reload it and review the change before trying again."
            ),
            Self::RateLimited {
                retry_after_seconds,
            } => format!(
                "The controller rate limited this request. Wait at least {retry_after_seconds} seconds before retrying."
            ),
            Self::DependencyUnavailable { operation } => format!(
                "The controller cannot currently serve {operation}. Reads may be retried with backoff; do not resubmit changes automatically."
            ),
            Self::ResourceNotFound { resource } => format!(
                "{resource} was not found. Refresh the catalogue; the resource may have changed or been removed."
            ),
            Self::ValidationFailed { fields } => format!(
                "Correct the highlighted fields ({}). The dialog remains open and no update was made.",
                fields.join(", ")
            ),
            Self::Unknown {
                code,
                correlation_id,
            } => format!(
                "The controller returned unrecognized code {code}. Include correlation id {correlation_id} and this code in a support report."
            ),
        }
    }

    fn acted(&self) -> Acted {
        match self {
            Self::OrgContextChanged { .. } => Acted::Partial,
            _ => Acted::Nothing,
        }
    }

    fn next(&self) -> Option<NextAction> {
        match self {
            Self::AuthenticationRequired { profile_id } | Self::SessionExpired { profile_id } => {
                Some(NextAction::SignIn(profile_id.clone()))
            }
            Self::RevisionConflict { .. }
            | Self::RateLimited { .. }
            | Self::DependencyUnavailable { .. }
            | Self::ResourceNotFound { .. } => Some(NextAction::Retry),
            Self::PermissionDenied { .. }
            | Self::OrgContextChanged { .. }
            | Self::ValidationFailed { .. }
            | Self::Unknown { .. } => None,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::AuthenticationRequired { .. } => "controller.authentication_required",
            Self::SessionExpired { .. } => "controller.session_expired",
            Self::PermissionDenied { .. } => "controller.permission_denied",
            Self::OrgContextChanged { .. } => "controller.org_context_changed",
            Self::RevisionConflict { .. } => "controller.revision_conflict",
            Self::RateLimited { .. } => "controller.rate_limited",
            Self::DependencyUnavailable { .. } => "controller.dependency_unavailable",
            Self::ResourceNotFound { .. } => "controller.resource_not_found",
            Self::ValidationFailed { .. } => "controller.validation_failed",
            Self::Unknown { .. } => "controller.unknown",
        }
    }
}

/// Failures while opening an interactive terminal or SFTP connection.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum ConnectError {
    /// The supplied target is incomplete or unsupported by the selected backend.
    #[error("invalid connection target {target}")]
    InvalidTarget {
        /// UI-safe target scope.
        target: String,
    },
    /// No connection could be established.
    #[error("could not reach {target}")]
    Unreachable {
        /// UI-safe endpoint scope.
        target: String,
    },
    /// The host-key prompt received no answer within 120 seconds.
    #[error("the host key for {target} was not answered within 120 seconds")]
    HostKeyUnanswered {
        /// UI-safe endpoint scope.
        target: String,
    },
    /// The user cancelled the host-key decision.
    #[error("the host key for {target} was not trusted")]
    HostKeyDeclined {
        /// UI-safe endpoint scope.
        target: String,
    },
    /// SSH authentication was rejected without exposing credential material.
    #[error("authentication was rejected for {target}")]
    AuthenticationRejected {
        /// UI-safe endpoint scope.
        target: String,
    },
    /// The user cancelled the connection attempt.
    #[error("the connection to {target} was cancelled")]
    Cancelled {
        /// UI-safe target scope.
        target: String,
    },
    /// A stored credential is needed and the local vault is locked.
    #[error("the vault is locked, so the credential for {target} cannot be used")]
    VaultLocked {
        /// UI-safe target scope.
        target: String,
    },
    /// A jump hop refused `direct-tcpip` forwarding to the next hop.
    #[error("{hop} refused to forward to {target}")]
    JumpForwardRefused {
        /// Hop that refused the forward.
        hop: String,
        /// Next endpoint in the chain.
        target: String,
    },
    /// A jump host or jump session referenced by the session or profile no longer exists.
    #[error("{hop} no longer exists")]
    JumpMissing {
        /// UI-safe description of the missing hop.
        hop: String,
    },
    /// The jump chain loops back onto itself.
    #[error("the jump chain for {target} contains a cycle")]
    JumpCycle {
        /// UI-safe target scope.
        target: String,
    },
    /// The jump chain exceeds the maximum number of hops.
    #[error("the jump chain for {target} exceeds {max} hops")]
    JumpDepthExceeded {
        /// UI-safe target scope.
        target: String,
        /// Maximum supported hops.
        max: usize,
    },
    /// The configured OpenSSH user certificate could not be parsed or does not match its key.
    #[error("the OpenSSH certificate for {target} is invalid")]
    CertificateInvalid {
        /// UI-safe target scope.
        target: String,
    },
    /// The configured OpenSSH user certificate is expired or not yet valid.
    #[error("the OpenSSH certificate for {target} has expired")]
    CertificateExpired {
        /// UI-safe target scope.
        target: String,
    },
    /// The Telnet peer refused the connection.
    #[error("the Telnet service at {target} refused the connection")]
    TelnetRefused {
        /// UI-safe target scope.
        target: String,
    },
    /// No Telnet service could be reached.
    #[error("no Telnet service could be reached at {target}")]
    TelnetUnreachable {
        /// UI-safe target scope.
        target: String,
    },
    /// The Telnet connection or handshake timed out.
    #[error("the Telnet connection to {target} timed out")]
    TelnetTimeout {
        /// UI-safe target scope.
        target: String,
    },
    /// The device rejected the auto-login credentials.
    #[error("the device at {target} rejected the credentials")]
    TelnetAuthRejected {
        /// UI-safe target scope.
        target: String,
    },
    /// The server rejected the OpenSSH user certificate.
    #[error("{target} rejected the OpenSSH certificate")]
    CertificateRejected {
        /// UI-safe target scope.
        target: String,
    },
    /// A controller-side connection failure.
    #[error(transparent)]
    Controller(#[from] ControllerError),
    /// An internal connection failure with a support correlation identifier.
    #[error("an internal connection error occurred for {target} (correlation id {correlation_id})")]
    Internal {
        /// UI-safe target scope.
        target: String,
        /// Log correlation identifier.
        correlation_id: String,
    },
}

impl ConnectError {
    /// Build an authentication failure and dispose of the resolved secret at the error boundary.
    ///
    /// The secret is never retained, formatted, or included in the returned error.
    #[must_use]
    pub fn authentication_rejected(
        target: impl Into<String>,
        rejected_secret: crate::Secret<String>,
    ) -> Self {
        drop(rejected_secret);
        Self::AuthenticationRejected {
            target: target.into(),
        }
    }
}

impl UserFacing for ConnectError {
    fn title(&self) -> &'static str {
        match self {
            Self::AuthenticationRejected { .. }
            | Self::CertificateInvalid { .. }
            | Self::CertificateExpired { .. }
            | Self::CertificateRejected { .. }
            | Self::TelnetAuthRejected { .. } => "Authentication failed",
            Self::Controller(error) => error.title(),
            _ => "Could not connect",
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::InvalidTarget { target } => {
                format!(
                    "The connection target {target} is incomplete or unavailable for this backend."
                )
            }
            Self::Unreachable { target } => {
                format!(
                    "No connection to {target} could be established. Check the endpoint and network before retrying."
                )
            }
            Self::HostKeyUnanswered { target } => format!(
                "The host-key decision for {target} was not answered within 120 seconds, so the handshake stopped without trusting the key."
            ),
            Self::HostKeyDeclined { target } => format!(
                "The host key for {target} was not trusted. No connection or trust-store change was made."
            ),
            Self::AuthenticationRejected { target } => format!(
                "The device at {target} rejected authentication. Review the selected credential profile; credential values are not shown."
            ),
            Self::Cancelled { target } => {
                format!("The connection to {target} was cancelled before it completed.")
            }
            Self::VaultLocked { target } => format!(
                "The credential for {target} is stored in the vault, which is locked. Unlock the vault and connect again; nothing was sent to the device."
            ),
            Self::JumpForwardRefused { hop, target } => format!(
                "{hop} refused to forward to {target}. Check AllowTcpForwarding yes on {hop}."
            ),
            Self::JumpMissing { hop } => {
                format!("{hop} no longer exists. Edit the session or profile.")
            }
            Self::JumpCycle { target } => format!(
                "The jump chain for {target} loops back on itself. Edit the jump host or session."
            ),
            Self::JumpDepthExceeded { target, max } => format!(
                "The jump chain for {target} exceeds the maximum of {max} hops. Shorten the chain before connecting."
            ),
            Self::CertificateInvalid { target } => format!(
                "The OpenSSH certificate for {target} is invalid or does not match its private key. Review the credential profile."
            ),
            Self::CertificateExpired { target } => format!(
                "The OpenSSH certificate for {target} is not valid at this time. Replace it in the credential profile."
            ),
            Self::TelnetRefused { target } => format!(
                "The Telnet service at {target} refused the connection. Check that the device's Telnet service is listening on that port."
            ),
            Self::TelnetUnreachable { target } => format!(
                "No Telnet service could be reached at {target}. Check the endpoint and network before retrying."
            ),
            Self::TelnetTimeout { target } => format!(
                "The Telnet connection to {target} timed out before the service answered. Check the endpoint and retry."
            ),
            Self::TelnetAuthRejected { target } => format!(
                "The device at {target} rejected the credentials. Review the selected credential profile; credential values are not shown."
            ),
            Self::CertificateRejected { target } => format!(
                "{target} rejected the OpenSSH certificate. Review the credential profile and server CA trust."
            ),
            Self::Controller(error) => error.detail(),
            Self::Internal {
                target,
                correlation_id,
            } => format!(
                "An internal error stopped the connection to {target}. Include correlation id {correlation_id} in a support report."
            ),
        }
    }

    fn acted(&self) -> Acted {
        match self {
            Self::Controller(error) => error.acted(),
            _ => Acted::Nothing,
        }
    }

    fn next(&self) -> Option<NextAction> {
        match self {
            Self::Unreachable { .. }
            | Self::Cancelled { .. }
            | Self::JumpForwardRefused { .. }
            | Self::TelnetRefused { .. }
            | Self::TelnetUnreachable { .. }
            | Self::TelnetTimeout { .. }
            | Self::Internal { .. } => Some(NextAction::Retry),
            Self::HostKeyUnanswered { .. } | Self::HostKeyDeclined { .. } => {
                Some(NextAction::TrustHostKey)
            }
            Self::AuthenticationRejected { .. }
            | Self::CertificateInvalid { .. }
            | Self::CertificateExpired { .. }
            | Self::CertificateRejected { .. }
            | Self::TelnetAuthRejected { .. } => Some(NextAction::OpenSettings(Page::Profiles)),
            Self::JumpMissing { .. } | Self::JumpCycle { .. } | Self::JumpDepthExceeded { .. } => {
                Some(NextAction::OpenSettings(Page::JumpHosts))
            }
            Self::VaultLocked { .. } => Some(NextAction::UnlockVault),
            Self::Controller(error) => error.next(),
            Self::InvalidTarget { .. } => None,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::InvalidTarget { .. } => "session.invalid_target",
            Self::Unreachable { .. } => "session.unreachable",
            Self::HostKeyUnanswered { .. } => "ssh.host_key.unanswered",
            Self::HostKeyDeclined { .. } => "ssh.host_key.declined",
            Self::AuthenticationRejected { .. } => "ssh.auth.rejected",
            Self::Cancelled { .. } => "session.cancelled",
            Self::VaultLocked { .. } => "vault.locked",
            Self::JumpForwardRefused { .. } => "ssh.jump.forward_refused",
            Self::JumpMissing { .. } => "ssh.jump.missing",
            Self::JumpCycle { .. } => "ssh.jump.cycle",
            Self::JumpDepthExceeded { .. } => "ssh.jump.depth_exceeded",
            Self::CertificateInvalid { .. } => "ssh.auth.certificate_invalid",
            Self::CertificateExpired { .. } => "ssh.auth.certificate_expired",
            Self::CertificateRejected { .. } => "ssh.auth.certificate_rejected",
            Self::TelnetRefused { .. } => "telnet.connect.refused",
            Self::TelnetUnreachable { .. } => "telnet.connect.unreachable",
            Self::TelnetTimeout { .. } => "telnet.timeout",
            Self::TelnetAuthRejected { .. } => "telnet.auth.rejected",
            Self::Controller(error) => error.code(),
            Self::Internal { .. } => "session.internal",
        }
    }
}

/// Failures from backend catalogue, file, topology, assistant, and recording services.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum BackendError {
    /// A requested resource does not exist.
    #[error("{resource} was not found")]
    NotFound {
        /// UI-safe resource name.
        resource: String,
    },
    /// A supplied field is invalid; the rejected value is not retained.
    #[error("the field {field} is invalid")]
    InvalidInput {
        /// UI-safe field path.
        field: String,
    },
    /// A backend service is temporarily unavailable.
    #[error("{service} is unavailable")]
    Unavailable {
        /// UI-safe service name.
        service: String,
    },
    /// An operation failed without retaining an implementation error or secret payload.
    #[error("{operation} failed (correlation id {correlation_id})")]
    OperationFailed {
        /// UI-safe operation name.
        operation: String,
        /// Log correlation identifier.
        correlation_id: String,
        /// Actual operation outcome known by the backend; controls whether retry is safe.
        acted: Acted,
    },
    /// A resource cannot be deleted while other records still reference it.
    #[error("{resource} is still in use")]
    InUse {
        /// UI-safe resource name.
        resource: String,
        /// Names of the records using this resource.
        users: Vec<String>,
    },
    /// A resource of that name already exists.
    #[error("{resource} already exists")]
    AlreadyExists {
        /// UI-safe resource name.
        resource: String,
    },
    /// A file changed on disk after it was read, so nothing was written over it.
    #[error("{resource} changed on disk")]
    ChangedOnDisk {
        /// UI-safe resource name.
        resource: String,
    },
    /// A stored secret is needed and the local vault is locked.
    #[error("the vault is locked")]
    VaultLocked,
    /// A remote file server refused an operation (`docs/11` M2-T10). `reason` is
    /// one of the backend's fixed phrases, never text the server sent.
    #[error("{operation} {path} was refused: {reason}")]
    FileRefused {
        /// UI-safe operation name, such as "Rename".
        operation: String,
        /// The remote path the operation named.
        path: String,
        /// Why, in the backend's words.
        reason: String,
    },
    /// A model provider refused or failed a request. The text is the provider
    /// error's own user-facing text, already scrubbed of credentials.
    #[error("{title}")]
    Provider {
        /// Stable dotted code for logs and support.
        code: &'static str,
        /// Short heading.
        title: &'static str,
        /// What happened, scrubbed.
        detail: String,
        /// The next safe action, if one exists.
        next: Option<NextAction>,
    },
    /// A controller API failure.
    #[error(transparent)]
    Controller(#[from] ControllerError),
}

impl UserFacing for BackendError {
    fn title(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "Resource not found",
            Self::InvalidInput { .. } => "Check the entered values",
            Self::Unavailable { .. } => "Service unavailable",
            Self::OperationFailed { .. } => "Operation failed",
            Self::AlreadyExists { .. } => "Already exists",
            Self::ChangedOnDisk { .. } => "File changed on disk",
            Self::VaultLocked => "Vault locked",
            Self::InUse { .. } => "Still in use",
            Self::FileRefused { .. } => "File operation refused",
            Self::Provider { title, .. } => title,
            Self::Controller(error) => error.title(),
        }
    }

    fn detail(&self) -> String {
        match self {
            Self::NotFound { resource } => {
                format!("{resource} was not found. Refresh the current view before retrying.")
            }
            Self::InvalidInput { field } => {
                format!("The value for {field} is invalid. Correct it and try again.")
            }
            Self::Unavailable { service } => {
                format!(
                    "{service} is currently unavailable. No change was made; retry when it is reachable."
                )
            }
            Self::OperationFailed {
                operation,
                correlation_id,
                acted,
            } => {
                let outcome = match acted {
                    Acted::Nothing => "No change was made, so retry is safe.",
                    Acted::Partial => {
                        "Some changes may have been applied; inspect the current state before any further action."
                    }
                    Acted::Done => {
                        "The requested change completed before a later step failed; do not repeat it."
                    }
                };
                format!(
                    "{operation} failed. {outcome} Include correlation id {correlation_id} in a support report."
                )
            }
            Self::AlreadyExists { resource } => {
                format!("{resource} already exists. Choose another name; nothing was changed.")
            }
            Self::ChangedOnDisk { resource } => format!(
                "{resource} was changed on disk after it was read, so nothing was written over it. Open it again to see the new version."
            ),
            Self::VaultLocked => {
                "The vault is locked. Unlock it with the master password and try again; nothing was changed.".to_owned()
            }
            Self::InUse { resource, users } => format!(
                "{resource} cannot be deleted because it is used by: {}. Remove those references first.",
                users.join(", ")
            ),
            Self::FileRefused {
                operation,
                path,
                reason,
            } => format!("{operation} {path} was refused: {reason}."),
            Self::Provider { detail, .. } => detail.clone(),
            Self::Controller(error) => error.detail(),
        }
    }

    fn acted(&self) -> Acted {
        match self {
            Self::OperationFailed { acted, .. } => *acted,
            Self::Controller(error) => error.acted(),
            _ => Acted::Nothing,
        }
    }

    fn next(&self) -> Option<NextAction> {
        match self {
            Self::NotFound { .. }
            | Self::ChangedOnDisk { .. }
            | Self::Unavailable { .. }
            | Self::OperationFailed {
                acted: Acted::Nothing,
                ..
            } => Some(NextAction::Retry),
            Self::OperationFailed { .. }
            | Self::InvalidInput { .. }
            | Self::AlreadyExists { .. }
            | Self::InUse { .. }
            | Self::FileRefused { .. } => None,
            Self::VaultLocked => Some(NextAction::UnlockVault),
            Self::Provider { next, .. } => next.clone(),
            Self::Controller(error) => error.next(),
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "backend.not_found",
            Self::InvalidInput { .. } => "backend.invalid_input",
            Self::Unavailable { .. } => "backend.unavailable",
            Self::OperationFailed { .. } => "backend.operation_failed",
            Self::InUse { .. } => "backend.in_use",
            Self::FileRefused { .. } => "backend.file_refused",
            Self::AlreadyExists { .. } => "backend.already_exists",
            Self::ChangedOnDisk { .. } => "backend.changed_on_disk",
            Self::VaultLocked => "vault.locked",
            Self::Provider { code, .. } => code,
            Self::Controller(error) => error.code(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Secret;

    const CANARY: &str = "nsn-error-secret-canary-9d173";

    fn controller_cases() -> Vec<(
        ControllerError,
        &'static str,
        &'static str,
        Acted,
        Option<NextAction>,
    )> {
        vec![
            (
                ControllerError::AuthenticationRequired {
                    profile_id: "work".into(),
                },
                "Sign in required",
                "controller.authentication_required",
                Acted::Nothing,
                Some(NextAction::SignIn("work".into())),
            ),
            (
                ControllerError::SessionExpired {
                    profile_id: "work".into(),
                },
                "Session expired",
                "controller.session_expired",
                Acted::Nothing,
                Some(NextAction::SignIn("work".into())),
            ),
            (
                ControllerError::PermissionDenied {
                    operation: "terminal.open".into(),
                },
                "Permission denied",
                "controller.permission_denied",
                Acted::Nothing,
                None,
            ),
            (
                ControllerError::OrgContextChanged {
                    profile_id: "work".into(),
                },
                "Organization changed",
                "controller.org_context_changed",
                Acted::Partial,
                None,
            ),
            (
                ControllerError::RevisionConflict {
                    resource: "topology view".into(),
                },
                "Resource changed",
                "controller.revision_conflict",
                Acted::Nothing,
                Some(NextAction::Retry),
            ),
            (
                ControllerError::RateLimited {
                    retry_after_seconds: 17,
                },
                "Rate limited",
                "controller.rate_limited",
                Acted::Nothing,
                Some(NextAction::Retry),
            ),
            (
                ControllerError::DependencyUnavailable {
                    operation: "device catalogue".into(),
                },
                "Controller unavailable",
                "controller.dependency_unavailable",
                Acted::Nothing,
                Some(NextAction::Retry),
            ),
            (
                ControllerError::ResourceNotFound {
                    resource: "device core-rtr-01".into(),
                },
                "Resource not found",
                "controller.resource_not_found",
                Acted::Nothing,
                Some(NextAction::Retry),
            ),
            (
                ControllerError::ValidationFailed {
                    fields: vec!["name".into()],
                },
                "Check the entered values",
                "controller.validation_failed",
                Acted::Nothing,
                None,
            ),
            (
                ControllerError::Unknown {
                    code: "NEW_CONTROLLER_CODE".into(),
                    correlation_id: "corr-123".into(),
                },
                "Controller request failed",
                "controller.unknown",
                Acted::Nothing,
                None,
            ),
        ]
    }

    fn assert_case<E: UserFacing + std::fmt::Debug + std::fmt::Display>(
        error: &E,
        title: &str,
        code: &str,
        acted: Acted,
        next: Option<&NextAction>,
    ) {
        assert_eq!(error.title(), title);
        assert_eq!(error.code(), code);
        assert_eq!(error.code(), code, "error codes must be stable");
        assert_eq!(error.acted(), acted);
        assert_eq!(error.next().as_ref(), next);
        for rendered in [error.detail(), format!("{error}"), format!("{error:?}")] {
            assert_ne!(rendered, "");
            assert!(!rendered.contains(CANARY));
        }
    }

    #[test]
    fn every_controller_variant_has_safe_stable_user_facing_behaviour() {
        let supplied_secret = Secret::new(CANARY.to_owned());
        for (error, title, code, acted, next) in controller_cases() {
            if matches!(error, ControllerError::RateLimited { .. }) {
                assert!(error.detail().contains("17 seconds"));
            }
            if matches!(error, ControllerError::Unknown { .. }) {
                assert!(error.detail().contains("NEW_CONTROLLER_CODE"));
                assert!(error.detail().contains("corr-123"));
            }
            assert_case(&error, title, code, acted, next.as_ref());
            assert!(!error.detail().contains(supplied_secret.expose_secret()));
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn every_connect_variant_has_safe_stable_user_facing_behaviour() {
        let cases = vec![
            (
                ConnectError::InvalidTarget {
                    target: "core-rtr-01:22".into(),
                },
                "Could not connect",
                "session.invalid_target",
                None,
            ),
            (
                ConnectError::Unreachable {
                    target: "core-rtr-01:22".into(),
                },
                "Could not connect",
                "session.unreachable",
                Some(NextAction::Retry),
            ),
            (
                ConnectError::HostKeyUnanswered {
                    target: "core-rtr-01:22".into(),
                },
                "Could not connect",
                "ssh.host_key.unanswered",
                Some(NextAction::TrustHostKey),
            ),
            (
                ConnectError::HostKeyDeclined {
                    target: "core-rtr-01:22".into(),
                },
                "Could not connect",
                "ssh.host_key.declined",
                Some(NextAction::TrustHostKey),
            ),
            (
                ConnectError::authentication_rejected(
                    "core-rtr-01:22",
                    Secret::new(CANARY.to_owned()),
                ),
                "Authentication failed",
                "ssh.auth.rejected",
                Some(NextAction::OpenSettings(Page::Profiles)),
            ),
            (
                ConnectError::Cancelled {
                    target: "core-rtr-01:22".into(),
                },
                "Could not connect",
                "session.cancelled",
                Some(NextAction::Retry),
            ),
            (
                ConnectError::VaultLocked {
                    target: "core-rtr-01:22".into(),
                },
                "Could not connect",
                "vault.locked",
                Some(NextAction::UnlockVault),
            ),
            (
                ConnectError::Internal {
                    target: "core-rtr-01:22".into(),
                    correlation_id: "corr-connect".into(),
                },
                "Could not connect",
                "session.internal",
                Some(NextAction::Retry),
            ),
            (
                ConnectError::TelnetRefused {
                    target: "core-rtr-01:23".into(),
                },
                "Could not connect",
                "telnet.connect.refused",
                Some(NextAction::Retry),
            ),
            (
                ConnectError::TelnetUnreachable {
                    target: "core-rtr-01:23".into(),
                },
                "Could not connect",
                "telnet.connect.unreachable",
                Some(NextAction::Retry),
            ),
            (
                ConnectError::TelnetTimeout {
                    target: "core-rtr-01:23".into(),
                },
                "Could not connect",
                "telnet.timeout",
                Some(NextAction::Retry),
            ),
            (
                ConnectError::TelnetAuthRejected {
                    target: "core-rtr-01:23".into(),
                },
                "Authentication failed",
                "telnet.auth.rejected",
                Some(NextAction::OpenSettings(Page::Profiles)),
            ),
        ];
        for (error, title, code, next) in cases {
            assert_case(&error, title, code, Acted::Nothing, next.as_ref());
        }
        let wrapped = ConnectError::Controller(ControllerError::SessionExpired {
            profile_id: "work".into(),
        });
        assert_case(
            &wrapped,
            "Session expired",
            "controller.session_expired",
            Acted::Nothing,
            Some(&NextAction::SignIn("work".into())),
        );
    }

    #[test]
    fn every_backend_variant_has_safe_stable_user_facing_behaviour() {
        let cases = vec![
            (
                BackendError::VaultLocked,
                "Vault locked",
                "vault.locked",
                Some(NextAction::UnlockVault),
            ),
            (
                BackendError::AlreadyExists {
                    resource: "topology".into(),
                },
                "Already exists",
                "backend.already_exists",
                None,
            ),
            (
                BackendError::ChangedOnDisk {
                    resource: "topology file".into(),
                },
                "File changed on disk",
                "backend.changed_on_disk",
                Some(NextAction::Retry),
            ),
            (
                BackendError::NotFound {
                    resource: "recording".into(),
                },
                "Resource not found",
                "backend.not_found",
                Some(NextAction::Retry),
            ),
            (
                BackendError::InvalidInput {
                    field: "name".into(),
                },
                "Check the entered values",
                "backend.invalid_input",
                None,
            ),
            (
                BackendError::Unavailable {
                    service: "topology".into(),
                },
                "Service unavailable",
                "backend.unavailable",
                Some(NextAction::Retry),
            ),
            (
                BackendError::OperationFailed {
                    operation: "upload".into(),
                    correlation_id: "corr-upload".into(),
                    acted: Acted::Nothing,
                },
                "Operation failed",
                "backend.operation_failed",
                Some(NextAction::Retry),
            ),
        ];
        for (error, title, code, next) in cases {
            assert_case(&error, title, code, Acted::Nothing, next.as_ref());
        }
        let wrapped = BackendError::Controller(ControllerError::OrgContextChanged {
            profile_id: "work".into(),
        });
        assert_case(
            &wrapped,
            "Organization changed",
            "controller.org_context_changed",
            Acted::Partial,
            None,
        );
    }

    #[test]
    fn operation_failed_preserves_outcome_and_only_retries_without_changes() {
        for (acted, next, explanation) in [
            (Acted::Nothing, Some(NextAction::Retry), "retry is safe"),
            (Acted::Partial, None, "Some changes may have been applied"),
            (Acted::Done, None, "do not repeat it"),
        ] {
            let error = BackendError::OperationFailed {
                operation: "rename".into(),
                correlation_id: "corr-rename".into(),
                acted,
            };
            assert_case(
                &error,
                "Operation failed",
                "backend.operation_failed",
                acted,
                next.as_ref(),
            );
            assert!(error.detail().contains(explanation));
        }
    }
}
