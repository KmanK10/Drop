use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::Duration;

use drop_core::{
    check_for_update, CopyPayload, Downloaded, DropClient, DropError, LatestRelease, Snapshot, UnlockMaterial,
    UpdateCheck, PACKAGE_VERSION,
};
use zeroize::{Zeroize, Zeroizing};

pub enum Command {
    SignIn {
        server: String,
        username: String,
        password: Zeroizing<String>,
    },
    UploadText(String),
    UploadBytes {
        name: String,
        mime: String,
        bytes: Zeroizing<Vec<u8>>,
    },
    UploadPaths(Vec<std::path::PathBuf>),
    Copy(String),
    Download(String),
    Delete(String),
    SignOut,
    PrepareBiometric,
    Restore {
        server: String,
        username: String,
        material: Zeroizing<Vec<u8>>,
    },
    StorePin {
        pin: Zeroizing<String>,
        epoch: u64,
    },
    ChangePin {
        current: Zeroizing<String>,
        new_pin: Zeroizing<String>,
        epoch: u64,
    },
    ChangePassword {
        current: Zeroizing<String>,
        next: Zeroizing<String>,
    },
    DeleteAccount,
    UnlockPin {
        server: String,
        username: String,
        pin: Zeroizing<String>,
    },
    /// Ask GitHub for the latest public release. `prompted` is true when the
    /// person chose Check for updates, so up-to-date and network errors surface.
    CheckUpdate { prompted: bool },
    Shutdown {
        keep_session: bool,
    },
}

pub use crate::focus::ErrorSurface;

pub enum WorkerEvent {
    Snapshot(Snapshot),
    Status(String),
    Error { message: String, surface: ErrorSurface },
    SignedOut,
    Copy(CopyPayload),
    Download(Downloaded),
    BiometricMaterial(Zeroizing<Vec<u8>>),
    BiometricUnlocked { epoch: u64, material: Zeroizing<Vec<u8>> },
    BiometricStored { epoch: u64 },
    BiometricCanceled { epoch: u64 },
    BiometricFailed { epoch: u64, message: String },
    PinStored { epoch: u64 },
    PinRejected,
    PinFailed { message: String },
    PasswordChanged { snapshot: Snapshot, pin_kept: bool },
    AccountDeleted,
    /// A newer GitHub release exists. `prompted` mirrors the check that found it.
    UpdateAvailable { prompted: bool, latest: LatestRelease },
    /// Manual check finished with no update, or a launch check finished quietly.
    UpdateStatus { prompted: bool, message: String },
}

fn interrupt_error(message: impl Into<String>) -> WorkerEvent {
    WorkerEvent::Error {
        message: message.into(),
        surface: ErrorSurface::Interrupt,
    }
}

fn quiet_error(message: impl Into<String>) -> WorkerEvent {
    WorkerEvent::Error {
        message: message.into(),
        surface: ErrorSurface::Quiet,
    }
}

/// Sends a worker result and wakes the UI thread.
///
/// The window used to poll this channel every 200ms, including while it was
/// hidden. Waking on each result lets a hidden window sleep until sync has news.
struct NotifyingSender {
    tx: Sender<WorkerEvent>,
    wake: Box<dyn Fn() + Send>,
}

impl NotifyingSender {
    fn send(&self, event: WorkerEvent) -> Result<(), std::sync::mpsc::SendError<WorkerEvent>> {
        let result = self.tx.send(event);
        if result.is_ok() {
            (self.wake)();
        }
        result
    }
}

pub fn spawn(
    rx: Receiver<Command>,
    tx: Sender<WorkerEvent>,
    wake: impl Fn() + Send + 'static,
) -> std::thread::JoinHandle<()> {
    let tx = NotifyingSender {
        tx,
        wake: Box::new(wake),
    };
    std::thread::spawn(move || run(rx, tx))
}

fn run(rx: Receiver<Command>, tx: NotifyingSender) {
    let mut client: Option<DropClient> = None;
    loop {
        let command = match rx.recv_timeout(Duration::from_secs(4)) {
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) => {
                if needs_refresh(&client) {
                    if let Err(DropError::SignedOut) = refresh_client(&mut client, &tx) {
                        forget_session(&mut client, &tx);
                    }
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };

        match command {
            Command::Shutdown { keep_session } => {
                if let Some(mut current) = client.take() {
                    if !keep_session {
                        current.sign_out();
                    }
                }
                break;
            }
            Command::PrepareBiometric => {
                let Some(current) = client.as_ref() else {
                    let _ = tx.send(interrupt_error(DropError::Locked.to_string()));
                    continue;
                };
                match current.unlock_material().and_then(|material| material.encode()) {
                    Ok(bytes) => {
                        let _ = tx.send(WorkerEvent::BiometricMaterial(bytes));
                    }
                    Err(error) => {
                        let _ = tx.send(interrupt_error(error.to_string()));
                    }
                }
            }
            Command::Restore {
                server,
                username,
                material,
            } => restore_material(&mut client, &server, &username, material, &tx),
            Command::StorePin { mut pin, epoch } => {
                let Some(current) = client.as_ref() else {
                    pin.zeroize();
                    let _ = tx.send(WorkerEvent::PinFailed {
                        message: "Sign in with your password before turning this on.".into(),
                    });
                    continue;
                };
                match current.unlock_material().and_then(|material| material.encode()) {
                    Ok(bytes) => match crate::pin::store(pin.as_str(), &bytes) {
                        Ok(()) => {
                            pin.zeroize();
                            let _ = tx.send(WorkerEvent::PinStored { epoch });
                        }
                        Err(crate::pin::PinError::Failed(message)) => {
                            pin.zeroize();
                            let _ = tx.send(WorkerEvent::PinFailed { message });
                        }
                        Err(crate::pin::PinError::Wrong) => {
                            pin.zeroize();
                            let _ = tx.send(WorkerEvent::PinFailed {
                                message: "Couldn't store the PIN.".into(),
                            });
                        }
                    },
                    Err(error) => {
                        pin.zeroize();
                        let _ = tx.send(WorkerEvent::PinFailed {
                            message: error.to_string(),
                        });
                    }
                }
            }
            Command::ChangePin {
                mut current,
                mut new_pin,
                epoch,
            } => {
                if crate::pin::enrolled() {
                    match crate::pin::open(current.as_str()) {
                        Ok(mut plain) => {
                            plain.zeroize();
                        }
                        Err(crate::pin::PinError::Wrong) => {
                            current.zeroize();
                            new_pin.zeroize();
                            let _ = tx.send(WorkerEvent::PinRejected);
                            continue;
                        }
                        Err(crate::pin::PinError::Failed(message)) => {
                            current.zeroize();
                            new_pin.zeroize();
                            let _ = tx.send(WorkerEvent::PinFailed { message });
                            continue;
                        }
                    }
                }
                current.zeroize();
                let Some(active) = client.as_ref() else {
                    new_pin.zeroize();
                    let _ = tx.send(WorkerEvent::PinFailed {
                        message: "Sign in with your password before turning this on.".into(),
                    });
                    continue;
                };
                match active.unlock_material().and_then(|material| material.encode()) {
                    Ok(bytes) => match crate::pin::store(new_pin.as_str(), &bytes) {
                        Ok(()) => {
                            new_pin.zeroize();
                            let _ = tx.send(WorkerEvent::PinStored { epoch });
                        }
                        Err(crate::pin::PinError::Failed(message)) => {
                            new_pin.zeroize();
                            let _ = tx.send(WorkerEvent::PinFailed { message });
                        }
                        Err(crate::pin::PinError::Wrong) => {
                            new_pin.zeroize();
                            let _ = tx.send(WorkerEvent::PinFailed {
                                message: "Couldn't store the PIN.".into(),
                            });
                        }
                    },
                    Err(error) => {
                        new_pin.zeroize();
                        let _ = tx.send(WorkerEvent::PinFailed {
                            message: error.to_string(),
                        });
                    }
                }
            }
            Command::ChangePassword { mut current, mut next } => {
                let Some(active) = client.as_mut() else {
                    current.zeroize();
                    next.zeroize();
                    let _ = tx.send(interrupt_error("Sign in before changing the password."));
                    continue;
                };
                match active.change_password(current.as_str(), next.as_str()) {
                    Ok(snapshot) => {
                        current.zeroize();
                        next.zeroize();
                        // A new password means a new content key. The old PIN wrap
                        // cannot open it, and the screen does not ask for the PIN.
                        let pin_kept = !crate::pin::enrolled();
                        if !pin_kept {
                            crate::pin::delete();
                        }
                        let _ = tx.send(WorkerEvent::PasswordChanged { snapshot, pin_kept });
                    }
                    Err(error) => {
                        current.zeroize();
                        next.zeroize();
                        if matches!(error, DropError::SignedOut) {
                            let _ = tx.send(WorkerEvent::SignedOut);
                        } else {
                            let _ = tx.send(interrupt_error(error.to_string()));
                        }
                    }
                }
            }
            Command::UnlockPin {
                server,
                username,
                mut pin,
            } => match crate::pin::open(pin.as_str()) {
                Ok(material) => {
                    pin.zeroize();
                    restore_material(&mut client, &server, &username, material, &tx);
                }
                Err(crate::pin::PinError::Wrong) => {
                    pin.zeroize();
                    let _ = tx.send(WorkerEvent::PinRejected);
                }
                Err(crate::pin::PinError::Failed(message)) => {
                    pin.zeroize();
                    let _ = tx.send(WorkerEvent::PinFailed { message });
                }
            },
            Command::DeleteAccount => {
                let Some(mut current) = client.take() else {
                    let _ = tx.send(interrupt_error(DropError::Locked.to_string()));
                    continue;
                };
                match current.delete_account() {
                    Ok(()) => {
                        let _ = tx.send(WorkerEvent::AccountDeleted);
                    }
                    Err(error) => {
                        if !matches!(error, DropError::SignedOut) {
                            client = Some(current);
                        }
                        let _ = tx.send(interrupt_error(error.to_string()));
                    }
                }
            }
            Command::CheckUpdate { prompted } => match check_for_update(PACKAGE_VERSION) {
                Ok(UpdateCheck::Available { latest, .. }) => {
                    let _ = tx.send(WorkerEvent::UpdateAvailable { prompted, latest });
                }
                Ok(UpdateCheck::UpToDate { current }) => {
                    let message = if prompted {
                        format!("Drop {current} is up to date.")
                    } else {
                        String::new()
                    };
                    let _ = tx.send(WorkerEvent::UpdateStatus { prompted, message });
                }
                Err(error) => {
                    let message = if prompted {
                        error.to_string()
                    } else {
                        String::new()
                    };
                    let _ = tx.send(WorkerEvent::UpdateStatus { prompted, message });
                }
            },
            Command::SignOut => {
                if let Some(mut client) = client.take() {
                    client.sign_out();
                }
                let _ = tx.send(WorkerEvent::SignedOut);
            }
            Command::SignIn {
                server,
                username,
                mut password,
            } => {
                if let Some(mut previous) = client.take() {
                    previous.sign_out();
                }
                let _ = tx.send(WorkerEvent::Status("Signing in…".into()));
                match DropClient::connect(&server) {
                    Ok(mut next) => match next.sign_in(&username, password.as_str()) {
                        Ok(snapshot) => {
                            password.zeroize();
                            client = Some(next);
                            let _ = tx.send(WorkerEvent::Status(String::new()));
                            let _ = tx.send(WorkerEvent::Snapshot(snapshot));
                        }
                        Err(error) => {
                            password.zeroize();
                            let _ = tx.send(WorkerEvent::Status(String::new()));
                            let _ = tx.send(interrupt_error(error.to_string()));
                        }
                    },
                    Err(error) => {
                        password.zeroize();
                        let _ = tx.send(WorkerEvent::Status(String::new()));
                        let _ = tx.send(interrupt_error(error.to_string()));
                    }
                }
            }
            Command::UploadText(text) => {
                let Some(client) = client.as_mut() else {
                    let _ = tx.send(interrupt_error(DropError::Locked.to_string()));
                    continue;
                };
                let _ = tx.send(WorkerEvent::Status("Encrypting text…".into()));
                report(client.upload_text(&text), &tx);
            }
            Command::UploadBytes { name, mime, mut bytes } => {
                let Some(client) = client.as_mut() else {
                    bytes.zeroize();
                    let _ = tx.send(interrupt_error(DropError::Locked.to_string()));
                    continue;
                };
                let _ = tx.send(WorkerEvent::Status(format!("Encrypting {name}…")));
                let result = client.upload_file(&name, &mime, &bytes);
                bytes.zeroize();
                report(result, &tx);
            }
            Command::UploadPaths(paths) => {
                let Some(client) = client.as_mut() else {
                    let _ = tx.send(interrupt_error("Sign in before dropping files."));
                    continue;
                };
                let mut last = None;
                let mut failures = Vec::new();
                let mut uploaded = 0usize;
                for path in paths {
                    if path.is_dir() {
                        failures.push(DropError::Directory.to_string());
                        continue;
                    }
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "file".into());
                    let mime = mime_from_path(&path);
                    let bytes = match std::fs::read(&path) {
                        Ok(bytes) => Zeroizing::new(bytes),
                        Err(_) => {
                            failures.push(format!("Couldn't read {name}."));
                            continue;
                        }
                    };
                    let _ = tx.send(WorkerEvent::Status(format!("Encrypting {name}…")));
                    match client.upload_file(&name, &mime, &bytes) {
                        Ok(snapshot) => {
                            uploaded += 1;
                            last = Some(snapshot);
                        }
                        Err(error) => failures.push(error.to_string()),
                    }
                }
                if let Some(snapshot) = last {
                    let _ = tx.send(WorkerEvent::Snapshot(snapshot));
                }
                if failures.is_empty() {
                    let label = if uploaded == 1 { "Uploaded 1 file." } else { "" };
                    let message = if uploaded == 1 {
                        label.to_string()
                    } else {
                        format!("Uploaded {uploaded} files.")
                    };
                    let _ = tx.send(WorkerEvent::Status(message));
                } else {
                    let _ = tx.send(interrupt_error(failures.join(" ")));
                    if uploaded > 0 {
                        let _ = tx.send(WorkerEvent::Status(format!("Uploaded {uploaded}.")));
                    } else {
                        let _ = tx.send(WorkerEvent::Status(String::new()));
                    }
                }
            }
            Command::Copy(id) => {
                let Some(client) = client.as_mut() else {
                    let _ = tx.send(interrupt_error(DropError::Locked.to_string()));
                    continue;
                };
                match client.copy_item(&id) {
                    Ok(payload) => {
                        let _ = tx.send(WorkerEvent::Copy(payload));
                    }
                    Err(error) => {
                        let _ = tx.send(interrupt_error(error.to_string()));
                    }
                }
            }
            Command::Download(id) => {
                let Some(client) = client.as_mut() else {
                    let _ = tx.send(interrupt_error(DropError::Locked.to_string()));
                    continue;
                };
                match client.download_item(&id) {
                    Ok(file) => {
                        let _ = tx.send(WorkerEvent::Download(file));
                    }
                    Err(error) => {
                        let _ = tx.send(interrupt_error(error.to_string()));
                    }
                }
            }
            Command::Delete(id) => {
                let Some(client) = client.as_mut() else {
                    let _ = tx.send(interrupt_error(DropError::Locked.to_string()));
                    continue;
                };
                report(client.delete_item(&id), &tx);
            }
        }
    }
}

fn restore_material(
    client: &mut Option<DropClient>,
    server: &str,
    username: &str,
    mut material: Zeroizing<Vec<u8>>,
    tx: &NotifyingSender,
) {
    if let Some(mut previous) = client.take() {
        previous.sign_out();
    }
    let decoded = match UnlockMaterial::decode(&material) {
        Ok(decoded) => decoded,
        Err(error) => {
            material.zeroize();
            let _ = tx.send(interrupt_error(error.to_string()));
            return;
        }
    };
    material.zeroize();
    if decoded.username != username {
        let _ = tx.send(interrupt_error("Enter your password."));
        return;
    }
    let _ = tx.send(WorkerEvent::Status("Unlocking…".into()));
    match DropClient::connect(server) {
        Ok(mut next) => match next.restore(decoded) {
            Ok(snapshot) => {
                *client = Some(next);
                let _ = tx.send(WorkerEvent::Status(String::new()));
                let _ = tx.send(WorkerEvent::Snapshot(snapshot));
            }
            Err(error) => {
                let _ = tx.send(WorkerEvent::Status(String::new()));
                let _ = tx.send(interrupt_error(error.to_string()));
            }
        },
        Err(error) => {
            let _ = tx.send(WorkerEvent::Status(String::new()));
            let _ = tx.send(interrupt_error(error.to_string()));
        }
    }
}

fn needs_refresh(client: &Option<DropClient>) -> bool {
    client.as_ref().is_some_and(|client| client.is_unlocked())
}

fn refresh_client(client: &mut Option<DropClient>, tx: &NotifyingSender) -> Result<(), DropError> {
    let Some(current) = client.as_mut() else {
        return Ok(());
    };
    match current.refresh() {
        Ok(snapshot) => {
            let _ = tx.send(WorkerEvent::Snapshot(snapshot));
            Ok(())
        }
        Err(DropError::SignedOut) => Err(DropError::SignedOut),
        // Background sync. Network blips and other transient failures must not
        // steal focus; the UI records them quietly until the person opens Drop.
        Err(error) => {
            let _ = tx.send(quiet_error(error.to_string()));
            Ok(())
        }
    }
}

fn forget_session(client: &mut Option<DropClient>, tx: &NotifyingSender) {
    if let Some(mut current) = client.take() {
        current.sign_out();
    }
    let _ = tx.send(WorkerEvent::SignedOut);
}

fn report(result: Result<drop_core::Snapshot, DropError>, tx: &NotifyingSender) {
    match result {
        Ok(snapshot) => {
            let _ = tx.send(WorkerEvent::Status(String::new()));
            let _ = tx.send(WorkerEvent::Snapshot(snapshot));
        }
        Err(DropError::SignedOut) => {
            let _ = tx.send(WorkerEvent::SignedOut);
        }
        Err(error) => {
            let _ = tx.send(WorkerEvent::Status(String::new()));
            let _ = tx.send(interrupt_error(error.to_string()));
        }
    }
}

fn mime_from_path(path: &Path) -> String {
    match path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "html" | "htm" => "text/html",
        "csv" => "text/csv",
        "xml" => "application/xml",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "heic" => "image/heic",
        _ => "application/octet-stream",
    }
    .into()
}
