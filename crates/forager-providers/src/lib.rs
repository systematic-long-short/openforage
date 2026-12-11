mod adapters;
mod catalog;
pub mod cli_plan;
mod keys;

pub use adapters::{Completion, Message, Request, Usage, complete, verify};
pub use catalog::{CATALOG_URL, Catalog, ModelEntry, Price, ProviderEntry};
pub use cli_plan::{CliPlanStatus, CliVendor, builtin_cli_providers, probe_all, probe_vendor, run_native_login};
pub use keys::{key_for, store_key};

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("no key for {provider}: set {variables} or put the key in {file}")]
    NoKey {
        provider: String,
        variables: String,
        file: String,
    },
    #[error("{0} is not in the model catalogue; `forager models` lists the models you can use")]
    UnknownModel(String),
    #[error(
        "the Forager Agent cannot reach {0} yet; connect a native CLI plan or an API-key provider"
    )]
    NoAdapter(String),
    #[error("the model provider refused the call (HTTP {status}): {body}")]
    Refused { status: u16, body: String },
    #[error("{0} refused the key (HTTP {1}); check it and run `forager connect {0}` again")]
    KeyRefused(String, u16),
    #[error("{provider} subscription CLI is not ready: {message}")]
    CliNotReady { provider: String, message: String },
    #[error("{provider} subscription plan quota or rate limit reached: {message}")]
    PlanQuotaLimited {
        provider: String,
        message: String,
        retry_after_secs: Option<u64>,
    },
    #[error("the model provider could not be reached: {0}")]
    Unreachable(String),
    #[error("the model provider's answer could not be read: {0}")]
    Unreadable(String),
    #[error("the model catalogue could not be read: {0}")]
    Catalog(String),
}
