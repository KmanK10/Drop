//! When Drop may steal focus versus stay in the tray / menu bar.
//!
//! Background sync failures (offline, transient server errors) must not bring
//! the window forward. User-initiated failures and account-blocking events may.

/// How a worker error should reach the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorSurface {
    /// Keep Drop in the background. Show the message in-app only if the window
    /// is already open, and mirror a short note on the tray / menu-bar tooltip.
    Quiet,
    /// Bring the window forward. Use for actions the person just took, or for
    /// failures that block all use until they respond.
    Interrupt,
}

/// Whether this error should call `show_window` / activate the app.
pub fn error_steals_focus(surface: ErrorSurface) -> bool {
    matches!(surface, ErrorSurface::Interrupt)
}

/// Critical account-level events still open Drop so the person can sign in again.
pub fn critical_account_event_steals_focus() -> bool {
    true
}

/// Short tray / menu-bar wording for a stored issue. Empty errors yield `None`
/// so the tooltip can fall back to the signed-in username.
pub fn tray_issue_label(error: &str) -> Option<&str> {
    if error.is_empty() {
        return None;
    }
    if error == "Can't reach the server." {
        return Some("can't reach the server");
    }
    Some("sync issue")
}

#[cfg(test)]
mod tests {
    use super::{
        critical_account_event_steals_focus, error_steals_focus, tray_issue_label, ErrorSurface,
    };

    #[test]
    fn quiet_errors_do_not_steal_focus() {
        assert!(!error_steals_focus(ErrorSurface::Quiet));
    }

    #[test]
    fn interrupt_errors_steal_focus() {
        assert!(error_steals_focus(ErrorSurface::Interrupt));
    }

    #[test]
    fn signed_out_and_account_deleted_still_steal_focus() {
        assert!(critical_account_event_steals_focus());
    }

    #[test]
    fn tray_labels_network_and_other_sync_issues() {
        assert_eq!(tray_issue_label(""), None);
        assert_eq!(tray_issue_label("Can't reach the server."), Some("can't reach the server"));
        assert_eq!(tray_issue_label("Something went wrong."), Some("sync issue"));
    }
}
