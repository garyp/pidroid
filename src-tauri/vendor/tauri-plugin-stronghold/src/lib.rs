// Copyright 2019-2023 Tauri Programme within The Commons Conservancy
// SPDX-License-Identifier: Apache-2.0
// SPDX-License-Identifier: MIT

//! Store secrets and keys using the [IOTA Stronghold](https://github.com/iotaledger/stronghold.rs) encrypted database and secure runtime.
//!
//! # Deadlock fix (pidroid patch)
//!
//! `iota_stronghold` uses `std::sync::RwLock` (blocking) internally.
//! `tauri-plugin-stronghold` wraps the collection in a `std::sync::Mutex`.
//! Calling either from inside an `async` Tokio handler blocks the worker
//! thread, which on Android's limited Tokio pool can starve other handlers
//! and cause apparent deadlocks when two callers (main thread and agent
//! worker) both need Stronghold concurrently.
//!
//! Fix: every command that acquires the collection mutex OR calls into
//! iota_stronghold (initialize, destroy, save) is offloaded to
//! `tokio::task::spawn_blocking`.  Read-only helpers (get_store_record,
//! get_client, …) are synchronous inside iota_stronghold (RwLock::read) and
//! short-lived enough that a single `spawn_blocking` round-trip per command
//! is acceptable.

#![doc(
    html_logo_url = "https://github.com/tauri-apps/tauri/raw/dev/app-icon.png",
    html_favicon_url = "https://github.com/tauri-apps/tauri/raw/dev/app-icon.png"
)]

use std::{
    collections::HashMap,
    fmt,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use crypto::keys::bip39;
use iota_stronghold::{
    procedures::{
        BIP39Generate, BIP39Recover, Curve, Ed25519Sign, KeyType as StrongholdKeyType,
        MnemonicLanguage, PublicKey, Slip10Derive, Slip10DeriveInput, Slip10Generate,
        StrongholdProcedure,
    },
    Client, Location,
};
use serde::{de::Visitor, Deserialize, Deserializer};
use stronghold::{Error, Result, Stronghold};
use tauri::{
    plugin::{Builder as PluginBuilder, TauriPlugin},
    Manager, Runtime, State,
};
use zeroize::{Zeroize, Zeroizing};

#[cfg(feature = "kdf")]
pub mod kdf;

pub mod stronghold;

type PasswordHashFn = dyn Fn(&str) -> Vec<u8> + Send + Sync;

/// Inner collection type — a plain `HashMap` guarded by a blocking `Mutex`.
/// The `Arc` is cheap to clone and is moved into `spawn_blocking` closures
/// so the blocking lock acquisition never runs on a Tokio async thread.
///
/// Values are `Arc<Stronghold>` so we can clone the Arc cheaply under the
/// mutex and then release the lock before doing any long-running Stronghold
/// work (save, snapshot load, etc.).  Without this, the mutex would be held
/// for the entire duration of disk I/O, blocking concurrent IPC calls.
type InnerCollection = Arc<Mutex<HashMap<PathBuf, Arc<Stronghold>>>>;

#[derive(Default, Clone)]
struct StrongholdCollection(InnerCollection);

struct PasswordHashFunction(Box<PasswordHashFn>);

#[derive(Deserialize, Hash, Eq, PartialEq, Ord, PartialOrd)]
#[serde(untagged)]
enum BytesDto {
    Text(String),
    Raw(Vec<u8>),
}

impl AsRef<[u8]> for BytesDto {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Text(t) => t.as_ref(),
            Self::Raw(b) => b.as_ref(),
        }
    }
}

impl From<BytesDto> for Vec<u8> {
    fn from(v: BytesDto) -> Self {
        match v {
            BytesDto::Text(t) => t.as_bytes().to_vec(),
            BytesDto::Raw(b) => b,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "payload")]
enum LocationDto {
    Generic { vault: BytesDto, record: BytesDto },
    Counter { vault: BytesDto, counter: usize },
}

impl From<LocationDto> for Location {
    fn from(dto: LocationDto) -> Location {
        match dto {
            LocationDto::Generic { vault, record } => Location::generic(vault, record),
            LocationDto::Counter { vault, counter } => Location::counter(vault, counter),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "payload")]
#[allow(clippy::upper_case_acronyms)]
enum Slip10DeriveInputDto {
    Seed(LocationDto),
    Key(LocationDto),
}

impl From<Slip10DeriveInputDto> for Slip10DeriveInput {
    fn from(dto: Slip10DeriveInputDto) -> Slip10DeriveInput {
        match dto {
            Slip10DeriveInputDto::Seed(location) => Slip10DeriveInput::Seed(location.into()),
            Slip10DeriveInputDto::Key(location) => Slip10DeriveInput::Key(location.into()),
        }
    }
}

pub enum KeyType {
    Ed25519,
    X25519,
}

impl From<KeyType> for StrongholdKeyType {
    fn from(ty: KeyType) -> StrongholdKeyType {
        match ty {
            KeyType::Ed25519 => StrongholdKeyType::Ed25519,
            KeyType::X25519 => StrongholdKeyType::X25519,
        }
    }
}

impl<'de> Deserialize<'de> for KeyType {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct KeyTypeVisitor;

        impl Visitor<'_> for KeyTypeVisitor {
            type Value = KeyType;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("ed25519 or x25519")
            }

            fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                match value.to_lowercase().as_str() {
                    "ed25519" => Ok(KeyType::Ed25519),
                    "x25519" => Ok(KeyType::X25519),
                    _ => Err(serde::de::Error::custom("unknown key type")),
                }
            }
        }

        deserializer.deserialize_str(KeyTypeVisitor)
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "payload")]
#[allow(clippy::upper_case_acronyms)]
enum ProcedureDto {
    SLIP10Generate {
        output: LocationDto,
        #[serde(rename = "sizeBytes")]
        size_bytes: Option<usize>,
    },
    SLIP10Derive {
        chain: Vec<u32>,
        input: Slip10DeriveInputDto,
        output: LocationDto,
    },
    BIP39Recover {
        mnemonic: String,
        passphrase: Option<String>,
        output: LocationDto,
    },
    BIP39Generate {
        passphrase: Option<String>,
        output: LocationDto,
    },
    PublicKey {
        #[serde(rename = "type")]
        ty: KeyType,
        #[serde(rename = "privateKey")]
        private_key: LocationDto,
    },
    Ed25519Sign {
        #[serde(rename = "privateKey")]
        private_key: LocationDto,
        msg: String,
    },
}

impl From<ProcedureDto> for StrongholdProcedure {
    fn from(dto: ProcedureDto) -> StrongholdProcedure {
        match dto {
            ProcedureDto::SLIP10Generate { output, size_bytes } => {
                StrongholdProcedure::Slip10Generate(Slip10Generate {
                    output: output.into(),
                    size_bytes,
                })
            }
            ProcedureDto::SLIP10Derive {
                chain,
                input,
                output,
            } => StrongholdProcedure::Slip10Derive(Slip10Derive {
                curve: Curve::Ed25519,
                chain,
                input: input.into(),
                output: output.into(),
            }),
            ProcedureDto::BIP39Recover {
                mnemonic,
                passphrase,
                output,
            } => StrongholdProcedure::BIP39Recover(BIP39Recover {
                mnemonic: bip39::Mnemonic::from(mnemonic),
                passphrase: bip39::Passphrase::from(passphrase.unwrap_or_default()),
                output: output.into(),
            }),
            ProcedureDto::BIP39Generate { passphrase, output } => {
                StrongholdProcedure::BIP39Generate(BIP39Generate {
                    passphrase: bip39::Passphrase::from(passphrase.unwrap_or_default()),
                    output: output.into(),
                    language: MnemonicLanguage::English,
                })
            }
            ProcedureDto::PublicKey { ty, private_key } => {
                StrongholdProcedure::PublicKey(PublicKey {
                    ty: ty.into(),
                    private_key: private_key.into(),
                })
            }
            ProcedureDto::Ed25519Sign { private_key, msg } => {
                StrongholdProcedure::Ed25519Sign(Ed25519Sign {
                    private_key: private_key.into(),
                    msg: msg.as_bytes().to_vec(),
                })
            }
        }
    }
}

#[tauri::command]
async fn initialize(
    collection: State<'_, StrongholdCollection>,
    hash_function: State<'_, PasswordHashFunction>,
    snapshot_path: PathBuf,
    mut password: String,
) -> Result<()> {
    let hash = (hash_function.0)(&password);
    password.zeroize();
    // Stronghold::new may call load_snapshot (blocking file I/O + RwLock::write).
    // Move it onto a blocking thread so the Tokio async thread is not starved.
    // The mutex is held only briefly to insert the Arc<Stronghold> into the map;
    // the expensive Stronghold::new work happens before we lock.
    let inner = collection.0.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        // Build the Stronghold outside the mutex (the expensive part).
        let stronghold = Stronghold::new(snapshot_path.clone(), hash)?;
        // Only lock the mutex to insert — this is fast.
        inner.lock().unwrap().insert(snapshot_path, Arc::new(stronghold));
        Ok(())
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}


#[tauri::command]
async fn destroy(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
) -> Result<()> {
    // Remove the Stronghold from the collection, then save it outside the mutex.
    // Both the Mutex lock and stronghold.save() (RwLock::write) are blocking.
    let inner = collection.0.clone();
    let arc_opt = tokio::task::spawn_blocking(move || {
        inner.lock().unwrap().remove(&snapshot_path).map(|arc| (arc, snapshot_path))
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?;

    if let Some((arc, path)) = arc_opt {
        // Save outside the mutex. On error, re-insert.
        let result = tokio::task::spawn_blocking(move || {
            let save_result = arc.save();
            (arc, path, save_result)
        })
        .await
        .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?;

        let (arc, path, save_result) = result;
        if let Err(e) = save_result {
            let inner2 = collection.0.clone();
            let _ = tokio::task::spawn_blocking(move || {
                inner2.lock().unwrap().insert(path, arc);
            })
            .await;
            return Err(e);
        }
    }
    Ok(())
}

#[tauri::command]
async fn save(collection: State<'_, StrongholdCollection>, snapshot_path: PathBuf) -> Result<()> {
    // stronghold.save() calls commit_with_keyprovider which acquires
    // iota_stronghold's snapshot RwLock for writing — a blocking operation.
    // Offload to a blocking thread so concurrent async callers don't starve.
    //
    // KEY DESIGN: we get an Arc<Stronghold> clone under the mutex (fast, just
    // an Arc refcount bump), then DROP the mutex before calling save(). This
    // means concurrent initialize / get_store_record / save_store_record calls
    // can acquire the mutex while save() is doing its disk I/O.
    let arc = get_arc_stronghold_async(collection, snapshot_path).await?;
    tokio::task::spawn_blocking(move || arc.save())
        .await
        .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

#[tauri::command]
async fn create_client(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
) -> Result<()> {
    let stronghold = get_stronghold_async(collection, snapshot_path).await?;
    tokio::task::spawn_blocking(move || stronghold.create_client(client).map_err(Error::Stronghold))
        .await
        .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))??;
    Ok(())
}

#[tauri::command]
async fn load_client(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
) -> Result<()> {
    let stronghold = get_stronghold_async(collection, snapshot_path).await?;
    tokio::task::spawn_blocking(move || stronghold.load_client(client).map_err(Error::Stronghold))
        .await
        .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))??;
    Ok(())
}

#[tauri::command]
async fn get_store_record(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
    key: String,
) -> Result<Option<Vec<u8>>> {
    let client_handle = get_client_async(collection, snapshot_path, client).await?;
    tokio::task::spawn_blocking(move || {
        client_handle.store().get(key.as_ref()).map_err(Error::Stronghold)
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

#[tauri::command]
async fn save_store_record(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
    key: String,
    value: Vec<u8>,
    lifetime: Option<Duration>,
) -> Result<Option<Vec<u8>>> {
    let client_handle = get_client_async(collection, snapshot_path, client).await?;
    tokio::task::spawn_blocking(move || {
        client_handle
            .store()
            .insert(key.as_bytes().to_vec(), value, lifetime)
            .map_err(Error::Stronghold)
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

#[tauri::command]
async fn remove_store_record(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
    key: String,
) -> Result<Option<Vec<u8>>> {
    let client_handle = get_client_async(collection, snapshot_path, client).await?;
    tokio::task::spawn_blocking(move || {
        client_handle.store().delete(key.as_ref()).map_err(Error::Stronghold)
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

#[tauri::command]
async fn save_secret(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
    vault: BytesDto,
    record_path: BytesDto,
    secret: Vec<u8>,
) -> Result<()> {
    let client_handle = get_client_async(collection, snapshot_path, client).await?;
    tokio::task::spawn_blocking(move || {
        client_handle
            .vault(&vault)
            .write_secret(
                Location::generic(vault, record_path),
                Zeroizing::new(secret),
            )
            .map_err(Error::Stronghold)
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

#[tauri::command]
async fn remove_secret(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
    vault: BytesDto,
    record_path: BytesDto,
) -> Result<()> {
    let client_handle = get_client_async(collection, snapshot_path, client).await?;
    tokio::task::spawn_blocking(move || {
        client_handle
            .vault(vault)
            .delete_secret(record_path)
            .map(|_| ())
            .map_err(Error::Stronghold)
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

#[tauri::command]
async fn execute_procedure(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
    procedure: ProcedureDto,
) -> Result<Vec<u8>> {
    let client_handle = get_client_async(collection, snapshot_path, client).await?;
    tokio::task::spawn_blocking(move || {
        client_handle
            .execute_procedure(StrongholdProcedure::from(procedure))
            .map(|v| v.into())
            .map_err(Error::Procedure)
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

/// Acquire the inner `iota_stronghold::Stronghold` by cloning it from the
/// collection under a `spawn_blocking` so the blocking Mutex lock does not
/// run on a Tokio async thread.
async fn get_stronghold_async(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
) -> Result<iota_stronghold::Stronghold> {
    let inner = collection.0.clone();
    tokio::task::spawn_blocking(move || {
        let guard = inner.lock().unwrap();
        if let Some(stronghold) = guard.get(&snapshot_path) {
            Ok(stronghold.inner().clone())
        } else {
            Err(Error::StrongholdNotInitialized)
        }
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

/// Acquire a `Client` from the collection under `spawn_blocking`.
async fn get_client_async(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
    client: BytesDto,
) -> Result<Client> {
    let inner = collection.0.clone();
    tokio::task::spawn_blocking(move || {
        let guard = inner.lock().unwrap();
        if let Some(stronghold) = guard.get(&snapshot_path) {
            stronghold.get_client(client).map_err(Into::into)
        } else {
            Err(Error::StrongholdNotInitialized)
        }
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

/// Acquire a cheap `Arc<Stronghold>` clone from the collection under
/// `spawn_blocking`.  The Arc is used by the `save` command so it can hold
/// the collection mutex only for the brief refcount bump and then release it
/// before doing any disk I/O.
async fn get_arc_stronghold_async(
    collection: State<'_, StrongholdCollection>,
    snapshot_path: PathBuf,
) -> Result<Arc<Stronghold>> {
    let inner = collection.0.clone();
    tokio::task::spawn_blocking(move || {
        let guard = inner.lock().unwrap();
        guard
            .get(&snapshot_path)
            .cloned()
            .ok_or(Error::StrongholdNotInitialized)
    })
    .await
    .map_err(|e| Error::Stronghold(iota_stronghold::ClientError::Inner(e.to_string())))?
}

enum PasswordHashFunctionKind {
    #[cfg(feature = "kdf")]
    Argon2(PathBuf),
    Custom(Box<PasswordHashFn>),
}

pub struct Builder {
    password_hash_function: PasswordHashFunctionKind,
}

impl Builder {
    pub fn new<F: Fn(&str) -> Vec<u8> + Send + Sync + 'static>(password_hash_function: F) -> Self {
        Self {
            password_hash_function: PasswordHashFunctionKind::Custom(Box::new(
                password_hash_function,
            )),
        }
    }

    /// Initializes [`Self`] with argon2 as password hash function.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use tauri::Manager;
    /// tauri::Builder::default()
    ///     .setup(|app| {
    ///         let salt_path = app
    ///             .path()
    ///             .app_local_data_dir()
    ///             .expect("could not resolve app local data path")
    ///             .join("salt.txt");
    ///         app.handle().plugin(tauri_plugin_stronghold::Builder::with_argon2(&salt_path).build())?;
    ///         Ok(())
    ///     });
    /// ```
    #[cfg(feature = "kdf")]
    pub fn with_argon2(salt_path: &std::path::Path) -> Self {
        Self {
            password_hash_function: PasswordHashFunctionKind::Argon2(salt_path.to_owned()),
        }
    }

    pub fn build<R: Runtime>(self) -> TauriPlugin<R> {
        let password_hash_function = self.password_hash_function;

        // In debug builds, reduce the snapshot encryption work factor from the
        // production default (19, i.e. N=524288 → ~1 s on fast hardware, ~30 s
        // on an Android emulator) down to 1 (N=2 → sub-millisecond).
        //
        // This is applied unconditionally at plugin init time so it takes effect
        // before the first Stronghold::new() call, regardless of call order.
        //
        // Security: the reduced factor makes the vault trivially brute-forceable.
        // This is acceptable because:
        //   • debug builds never run on production hardware,
        //   • test credentials in CI are fake / ephemeral,
        //   • the change is stripped entirely from release builds by `cfg`.
        #[cfg(debug_assertions)]
        {
            // Make the discard explicit: log success or fall back to the secure
            // production default (N=19) on error.
            match iota_stronghold::engine::snapshot::try_set_encrypt_work_factor(1) {
                Ok(()) => eprintln!("[pidroid:stronghold] debug build: set encrypt work factor to 1"),
                Err(e) => eprintln!(
                    "[pidroid:stronghold] debug build: could NOT set encrypt work factor to 1 (using secure default): {:?}",
                    e
                ),
            }
        }

        let plugin_builder = PluginBuilder::new("stronghold").setup(move |app, _api| {
            app.manage(StrongholdCollection::default());
            app.manage(PasswordHashFunction(match password_hash_function {
                #[cfg(feature = "kdf")]
                PasswordHashFunctionKind::Argon2(path) => {
                    Box::new(move |p| kdf::KeyDerivation::argon2(p, &path))
                }
                PasswordHashFunctionKind::Custom(f) => f,
            }));
            Ok(())
        });

        Builder::invoke_stronghold_handlers_and_build(plugin_builder)
    }

    fn invoke_stronghold_handlers_and_build<R: Runtime>(
        builder: PluginBuilder<R>,
    ) -> TauriPlugin<R> {
        builder
            .invoke_handler(tauri::generate_handler![
                initialize,
                destroy,
                save,
                create_client,
                load_client,
                get_store_record,
                save_store_record,
                remove_store_record,
                save_secret,
                remove_secret,
                execute_procedure,
            ])
            .build()
    }
}
