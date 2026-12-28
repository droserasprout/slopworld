//! Agent bearer credentials and revocation. Tokens identify one session; current policy
//! in `session/caps.rs` authorizes other targets. Root credentials remain separate.
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug)]
pub(crate) struct CredentialPersistence;

impl std::fmt::Display for CredentialPersistence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("persisting agent credential")
    }
}

/// An agent identity with shared revocation state.
#[derive(Debug, Clone)]
pub struct AgentCredential {
    /// The authenticated agent name, bound to its saved identity by the credential store.
    pub grantor: String,
    /// All resolved copies share revocation state.
    pub(crate) revoked: Arc<AtomicBool>,
}

/// The capability that `auth` resolves from a request token.
/// `Root` gives the client read and write access to all sessions, including host sessions.
/// Agent credentials never authorize host sessions.
#[derive(Debug, Clone)]
pub enum Cap {
    Root,
    Browser(crate::application::browser_sessions::BrowserLease),
    Scoped(AgentCredential),
}

impl Cap {
    pub fn is_valid(&self) -> bool {
        match self {
            Cap::Root => true,
            Cap::Browser(lease) => lease.is_valid(),
            Cap::Scoped(g) => !g.revoked.load(Ordering::Acquire),
        }
    }

    pub fn principal(&self) -> Option<&str> {
        match self {
            Cap::Root | Cap::Browser(_) => None,
            Cap::Scoped(g) => Some(&g.grantor),
        }
    }
    /// Check whether this capability permits access to `session`.
    /// The caller supplies the session flag `is_host`. Root permits all access.
    /// The credential supplies self-access only. Other targets require current policy.
    pub fn allows(&self, session: &str, is_host: bool) -> bool {
        match self {
            Cap::Root | Cap::Browser(_) => self.is_valid(),
            Cap::Scoped(g) => self.is_valid() && !is_host && g.grantor == session,
        }
    }

    /// Only root can create sessions directly.
    pub fn may_create(&self) -> bool {
        matches!(self, Cap::Root | Cap::Browser(_))
    }
}

/// Compare a presented token with the root token without an early exit on the
/// first differing byte. Digests give both sides the same length.
fn same_secret(presented: &str, root: &str) -> bool {
    use sha2::{Digest, Sha256};
    let (presented, root) = (Sha256::digest(presented), Sha256::digest(root));
    presented
        .iter()
        .zip(root.iter())
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

#[derive(Debug, Clone)]
struct Entry {
    grant: AgentCredential,
    /// Stable identity checked before startup restores a process credential.
    grantor_state_id: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    credentials: Vec<StoredCredential>,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredCredential {
    token: String,
    grantor: String,
    grantor_state_id: String,
}

/// Private persisted process credentials, indexed by bearer token.
/// The default store supports capability tests that do not need disk persistence.
/// Clones share each grant's revocation flag, so revoking in a clone revokes
/// every resolved copy before the clone is published.
#[derive(Default, Clone)]
pub struct CredentialStore {
    path: Option<PathBuf>,
    by_token: HashMap<String, Entry>,
}

impl CredentialStore {
    #[cfg(test)]
    pub fn load(config: &Path) -> Result<Self> {
        Self::load_path(config.with_file_name("credentials.toml"))
    }

    pub(crate) fn load_data(data: &Path) -> Result<Self> {
        let path = crate::paths::normalize(data)?.join("credentials.toml");
        anyhow::ensure!(
            crate::paths::normalize(&path)? == path,
            "credential store aliases another path"
        );
        Self::load_path(path)
    }

    fn load_path(path: PathBuf) -> Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let metadata = match fs::metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(Self {
                        path: Some(path),
                        by_token: HashMap::new(),
                    });
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("checking {}", path.display()));
                }
            };
            if metadata.permissions().mode() & 0o777 != 0o600 {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                    .with_context(|| format!("securing {}", path.display()))?;
            }
        }

        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    path: Some(path),
                    by_token: HashMap::new(),
                });
            }
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        Self::decode(&text, &path)
    }

    fn decode(text: &str, path: &Path) -> Result<Self> {
        let file: File = crate::shared::secret_toml::from_str(text)
            .with_context(|| format!("parsing {}", path.display()))?;
        let mut by_token = HashMap::new();
        for stored in file.credentials {
            if !valid_token(&stored.token)
                || stored.grantor.trim().is_empty()
                || stored.grantor_state_id.is_empty()
            {
                bail!("invalid identity credential in {}", path.display());
            }
            let entry = Entry {
                grant: AgentCredential {
                    grantor: stored.grantor,
                    revoked: Default::default(),
                },
                grantor_state_id: stored.grantor_state_id,
            };
            if by_token.insert(stored.token, entry).is_some() {
                bail!("duplicate credential token in {}", path.display());
            }
        }

        Ok(Self {
            path: Some(path.to_owned()),
            by_token,
        })
    }

    /// Resolve the capability for a request. `root` is `[daemon] token`.
    /// A missing or whitespace-only root fails closed, even for live credentials.
    /// A valid root gives `Root` access only when the token matches.
    /// Any other token must identify a live credential. Otherwise, the request has no capability.
    pub fn resolve(&self, presented: Option<&str>, root: &str) -> Option<Cap> {
        if root.trim().is_empty() {
            return None;
        }
        match presented {
            Some(t) if same_secret(t, root) => Some(Cap::Root),
            Some(t) => self
                .by_token
                .get(t)
                .map(|entry| Cap::Scoped(entry.grant.clone())),
            None => None,
        }
    }

    /// Create and save the credential of one launch before returning its token. The stable
    /// identity lets startup drop credentials of deleted or replaced agents.
    pub(crate) fn mint_launch(&mut self, name: &str, state_id: &str) -> Result<String> {
        let token = loop {
            let token = gen_token().context(CredentialPersistence)?;
            if !self.by_token.contains_key(&token) {
                break token;
            }
        };
        self.by_token.insert(
            token.clone(),
            Entry {
                grant: AgentCredential {
                    grantor: name.into(),
                    revoked: Default::default(),
                },
                grantor_state_id: state_id.into(),
            },
        );
        if let Err(error) = self.persist() {
            self.by_token.remove(&token);
            return Err(error).context(CredentialPersistence);
        }
        Ok(token)
    }

    /// Revoke every credential of a session: its process ended, or its name is about to be
    /// reused.
    pub(crate) fn revoke_session(&mut self, name: &str) -> Result<bool> {
        self.revoke_matching(|entry| entry.grant.grantor == name)
    }

    pub(crate) fn prune_absent_launches(&mut self, panes: &HashSet<String>) -> Result<bool> {
        self.revoke_matching(|entry| !panes.contains(&entry.grant.grantor))
    }

    /// Remove credentials that do not match the current agent identities. Host terminals hold
    /// none, so `state_ids` leaves them out. This also removes credentials of agents that
    /// disappeared while the daemon was not running.
    pub fn prune_stale(&mut self, state_ids: &HashMap<String, String>) -> Result<bool> {
        self.revoke_matching(|entry| {
            state_ids.get(&entry.grant.grantor) != Some(&entry.grantor_state_id)
        })
    }

    fn revoke_matching(&mut self, matches: impl Fn(&Entry) -> bool) -> Result<bool> {
        let removed: Vec<String> = self
            .by_token
            .iter()
            .filter(|(_, entry)| matches(entry))
            .map(|(token, _)| token.clone())
            .collect();
        if removed.is_empty() {
            return Ok(false);
        }

        for token in removed {
            if let Some(entry) = self.by_token.remove(&token) {
                entry.grant.revoked.store(true, Ordering::Release);
            }
        }
        if let Err(error) = self.persist() {
            // If saving the reduced store fails, delete the stored bearer tokens.
            // This prevents a restart from restoring credentials that this process already revoked.
            if let Some(path) = &self.path {
                match fs::remove_file(path) {
                    Ok(()) => {
                        return Err(error)
                            .context("credential store cleared after revoke write failure");
                    }
                    Err(clear_error) if clear_error.kind() == std::io::ErrorKind::NotFound => {
                        return Err(error)
                            .context("credential store absent after revoke write failure");
                    }
                    Err(clear_error) => {
                        return Err(error).context(format!(
                            "credential revoke write failed and {} could not be cleared: {clear_error}",
                            path.display()
                        ));
                    }
                }
            }
            return Err(error).context("persisting credential revocation");
        }
        Ok(true)
    }

    fn persist(&self) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut credentials: Vec<StoredCredential> = self
            .by_token
            .iter()
            .map(|(token, entry)| StoredCredential {
                token: token.clone(),
                grantor: entry.grant.grantor.clone(),
                grantor_state_id: entry.grantor_state_id.clone(),
            })
            .collect();
        credentials.sort_by(|a, b| a.token.cmp(&b.token));
        let text = toml::to_string(&File { credentials })?;
        crate::paths::write_private_toml(path, &text)
            .with_context(|| format!("writing {}", path.display()))
    }

    /// The total number of stored credentials.
    pub fn count(&self) -> usize {
        self.by_token.len()
    }
}

fn valid_token(token: &str) -> bool {
    token.len() == 32 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Generate a root or scoped bearer token from 128 bits of `/dev/urandom` data.
/// Failure to read secure entropy must fail credential creation, not mint a guessable secret.
pub(crate) fn gen_token() -> Result<String> {
    let mut file = std::fs::File::open("/dev/urandom")
        .context("opening secure randomness for daemon credential")?;
    gen_token_from(&mut file)
}

fn gen_token_from(mut source: impl std::io::Read) -> Result<String> {
    let mut buf = [0u8; 16];
    source
        .read_exact(&mut buf)
        .context("reading secure randomness for agent credential")?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
#[path = "credentials_tests.rs"]
mod tests;
