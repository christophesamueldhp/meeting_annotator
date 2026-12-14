use annotator_core::openrouter::ApiBaseUrl;
use anyhow::{Result, anyhow};
use keyring::{Entry, Error};
use serde::Serialize;

const SERVICE: &str = "com.meetingannotator.desktop";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Account {
    OpenRouter,
    SelfHosted,
}

impl From<&ApiBaseUrl> for Account {
    fn from(url: &ApiBaseUrl) -> Self {
        if url.is_openrouter() {
            Self::OpenRouter
        } else {
            Self::SelfHosted
        }
    }
}

impl Account {
    fn entry(self) -> keyring::Result<Entry> {
        let name = match self {
            Self::OpenRouter => "openrouter_api_key",
            Self::SelfHosted => "self_hosted_api_key",
        };
        Entry::new(SERVICE, name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeySource {
    Keychain,
    Env,
    None,
}

pub(crate) trait SecretStore: Send + Sync {
    fn get(&self, account: Account) -> Result<Option<String>>;
    fn set(&self, account: Account, key: &str) -> Result<()>;
    fn delete(&self, account: Account) -> Result<()>;
}

pub(crate) fn stored_key(url: &ApiBaseUrl, secrets: &dyn SecretStore) -> Option<String> {
    secrets.get(url.into()).unwrap_or_else(|_| {
        crate::log::warn("could not read the API key from the system credential store");
        None
    })
}

pub(crate) fn key_with_fallback(
    url: &ApiBaseUrl,
    stored: Option<String>,
    read_env: impl FnOnce(&str) -> Option<String>,
) -> (String, ApiKeySource) {
    let nonempty = |key: String| {
        let key = key.trim();
        (!key.is_empty()).then(|| key.to_owned())
    };
    if let Some(key) = stored.and_then(nonempty) {
        (key, ApiKeySource::Keychain)
    } else if let Some(key) = read_env(url.key_env()).and_then(nonempty) {
        (key, ApiKeySource::Env)
    } else {
        (String::new(), ApiKeySource::None)
    }
}

pub(crate) struct KeyringStore;

impl SecretStore for KeyringStore {
    fn get(&self, account: Account) -> Result<Option<String>> {
        match account.entry().and_then(|entry| entry.get_password()) {
            Ok(key) => Ok(Some(key)),
            Err(Error::NoEntry) => Ok(None),
            Err(_) => Err(anyhow!(
                "Could not read the API key from the system credential store."
            )),
        }
    }

    fn set(&self, account: Account, key: &str) -> Result<()> {
        account
            .entry()
            .and_then(|entry| entry.set_password(key))
            .map_err(|_| anyhow!("Could not save the API key to the system credential store."))
    }

    fn delete(&self, account: Account) -> Result<()> {
        match account.entry().and_then(|entry| entry.delete_credential()) {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(_) => Err(anyhow!(
                "Could not clear the API key from the system credential store."
            )),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    pub(crate) struct MemoryStore(Mutex<HashMap<Account, String>>);

    impl SecretStore for MemoryStore {
        fn get(&self, account: Account) -> Result<Option<String>> {
            Ok(crate::lock(&self.0).get(&account).cloned())
        }

        fn set(&self, account: Account, key: &str) -> Result<()> {
            crate::lock(&self.0).insert(account, key.into());
            Ok(())
        }

        fn delete(&self, account: Account) -> Result<()> {
            crate::lock(&self.0).remove(&account);
            Ok(())
        }
    }
}
