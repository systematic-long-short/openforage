use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{ProviderEntry, ProviderError};

const CALL_TIMEOUT: Duration = Duration::from_mins(10);
const ANTHROPIC_VERSION: &str = "2023-06-01";
const VERIFY_TIMEOUT: Duration = Duration::from_secs(30);
const KEY_CHECKS: [(&str, &str); 1] = [("openrouter", "/key")];

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

pub struct Request<'a> {
    pub provider: &'a ProviderEntry,
    pub model: &'a str,
    pub key: &'a str,
    pub system: Option<&'a str>,
    pub messages: &'a [Message],
    pub max_tokens: u32,
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Completion {
    pub text: String,
    pub usage: Usage,
    pub billing_mode: String,
    pub latency_ms: u64,
}

/// Sends one model call to the request's provider.
///
/// # Errors
///
/// A [`ProviderError`] when the provider has no adapter, cannot be reached, refuses the call, or answers without text or usage.
pub fn complete(request: &Request<'_>) -> Result<Completion, ProviderError> {
    if let Some(vendor) = request.provider.cli_vendor() {
        return crate::cli_plan::complete_cli_plan(
            vendor,
            request.model,
            request.system,
            request.messages,
        );
    }
    let started = Instant::now();
    let base = request
        .provider
        .base_url()
        .ok_or_else(|| ProviderError::NoAdapter(request.provider.id.clone()))?;
    let mut done = if request.provider.id == "anthropic" {
        anthropic(request, &base)?
    } else {
        compatible(request, &base)?
    };
    done.latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(done)
}

/// Checks a key with the provider before it is stored: an endpoint that needs the key must accept it.
///
/// # Errors
///
/// [`ProviderError::Refused`] when the provider refuses the key, [`ProviderError::Unreachable`] when it does not answer,
/// and [`ProviderError::NoAdapter`] when the agent cannot reach the provider.
pub fn verify(provider: &ProviderEntry, key: &str) -> Result<(), ProviderError> {
    if let Some(vendor) = provider.cli_vendor() {
        let status = crate::cli_plan::probe_vendor(vendor);
        return if status.ready {
            Ok(())
        } else {
            Err(ProviderError::CliNotReady {
                provider: provider.id.clone(),
                message: status.status,
            })
        };
    }
    let base = provider
        .base_url()
        .ok_or_else(|| ProviderError::NoAdapter(provider.id.clone()))?;
    let path = KEY_CHECKS
        .iter()
        .find(|(id, _)| *id == provider.id)
        .map_or("/models", |(_, path)| *path);
    let call = ureq::get(&format!("{base}{path}")).timeout(VERIFY_TIMEOUT);
    let call = if provider.id == "anthropic" {
        call.set("x-api-key", key)
            .set("anthropic-version", ANTHROPIC_VERSION)
    } else {
        call.set("Authorization", &format!("Bearer {key}"))
    };
    match call.call() {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(status, _)) => {
            Err(ProviderError::KeyRefused(provider.id.clone(), status))
        }
        Err(error) => Err(ProviderError::Unreachable(error.to_string())),
    }
}

fn anthropic(request: &Request<'_>, base: &str) -> Result<Completion, ProviderError> {
    let body = json!({
        "model": request.model,
        "max_tokens": request.max_tokens,
        "system": request.system.unwrap_or_default(),
        "messages": request.messages,
    });
    let answer = post(
        &format!("{base}/messages"),
        &[
            ("x-api-key", request.key),
            ("anthropic-version", ANTHROPIC_VERSION),
        ],
        &body,
    )?;
    let text = answer["content"]
        .as_array()
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect::<String>()
        })
        .ok_or_else(|| ProviderError::Unreadable("no content".to_owned()))?;
    let usage = usage(&answer["usage"], "input_tokens", "output_tokens")?;
    Ok(Completion {
        text,
        usage,
        billing_mode: "api_key".to_owned(),
        latency_ms: 0,
    })
}

fn compatible(request: &Request<'_>, base: &str) -> Result<Completion, ProviderError> {
    let mut messages: Vec<Value> = request
        .system
        .map(|system| json!({"role": "system", "content": system}))
        .into_iter()
        .collect();
    messages.extend(request.messages.iter().map(|message| json!(message)));
    let body =
        json!({"model": request.model, "max_tokens": request.max_tokens, "messages": messages});
    let bearer = format!("Bearer {}", request.key);
    let answer = post(
        &format!("{base}/chat/completions"),
        &[("Authorization", bearer.as_str())],
        &body,
    )?;
    let text = answer["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| ProviderError::Unreadable("no message content".to_owned()))?
        .to_owned();
    let usage = usage(&answer["usage"], "prompt_tokens", "completion_tokens")?;
    Ok(Completion {
        text,
        usage,
        billing_mode: "api_key".to_owned(),
        latency_ms: 0,
    })
}

fn usage(value: &Value, input: &str, output: &str) -> Result<Usage, ProviderError> {
    let count = |name: &str| {
        value[name]
            .as_u64()
            .ok_or_else(|| ProviderError::Unreadable(format!("no {name} in the usage")))
    };
    Ok(Usage {
        input_tokens: count(input)?,
        output_tokens: count(output)?,
    })
}

fn post(url: &str, headers: &[(&str, &str)], body: &Value) -> Result<Value, ProviderError> {
    let mut call = ureq::post(url).timeout(CALL_TIMEOUT);
    for (name, value) in headers {
        call = call.set(name, value);
    }
    match call.send_json(body) {
        Ok(response) => response
            .into_json()
            .map_err(|error| ProviderError::Unreadable(error.to_string())),
        Err(ureq::Error::Status(status, response)) => Err(ProviderError::Refused {
            status,
            body: response
                .into_string()
                .unwrap_or_default()
                .chars()
                .take(400)
                .collect(),
        }),
        Err(error) => Err(ProviderError::Unreachable(error.to_string())),
    }
}
