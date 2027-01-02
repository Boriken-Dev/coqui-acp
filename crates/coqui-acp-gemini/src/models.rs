//! The models a key can use, as the Gemini API lists them.

use alloc::string::String;
use alloc::vec::Vec;

use coqui_acp_api::service::http;
use coqui_acp_api::{ModelInfo, ModelLimits, ModelListing, UnknownKind};
use serde::Deserialize;

use crate::ADDRESS;

/// The most models one page holds.
const PAGE: u32 = 1000;
const GENERATES: &str = "generateContent";

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    models: Vec<Row>,
    #[serde(rename = "nextPageToken")]
    next: Option<String>,
}

#[derive(Deserialize)]
struct Row {
    name: String,
    #[serde(rename = "displayName")]
    title: Option<String>,
    #[serde(rename = "inputTokenLimit")]
    input: Option<u64>,
    #[serde(rename = "outputTokenLimit")]
    output: Option<u64>,
    #[serde(default, rename = "supportedGenerationMethods")]
    methods: Vec<String>,
}

pub(crate) fn models(key: &str) -> ModelListing {
    let failed = |why: String| ModelListing::unavailable(UnknownKind::Failed, why);
    let (mut rows, mut models) = (0, Vec::new());
    let mut after: Option<String> = None;
    loop {
        let mut url = format!("{ADDRESS}/models?pageSize={PAGE}");
        if let Some(token) = &after {
            url.push_str("&pageToken=");
            url.push_str(token);
        }
        let reply = match http::get_json_with(&url, &[("x-goog-api-key", key)]) {
            Ok(reply) => reply,
            Err(why) => return failed(why.to_string()),
        };
        match reply.status {
            200..300 => {}
            // A key the service does not know is a bad request there.
            status @ (400 | 401 | 403) => {
                return failed(format!("the Gemini API refused the key (status {status})"));
            }
            status => {
                return failed(format!(
                    "the Gemini API answered {status} to its model list"
                ));
            }
        }
        let page = match serde_json::from_value::<Page>(reply.body) {
            Ok(page) => page,
            Err(why) => {
                return failed(format!("the Gemini API's model list cannot be read: {why}"));
            }
        };
        rows += page.models.len();
        models.extend(page.models.into_iter().filter_map(model));
        match page
            .next
            .filter(|next| !next.is_empty() && after.as_ref() != Some(next))
        {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    ModelListing::read("the Gemini API's model list", rows, models)
}

fn model(row: Row) -> Option<ModelInfo> {
    if !row.methods.iter().any(|method| method == GENERATES) {
        return None;
    }
    let mut model = ModelInfo::new(row.name.strip_prefix("models/").unwrap_or(&row.name));
    model.name = row.title.filter(|title| !title.is_empty());
    if row.input.is_some() || row.output.is_some() {
        let mut limits = ModelLimits::new();
        limits.context_tokens = row.input;
        limits.max_output_tokens = row.output;
        model.limits = Some(limits);
    }
    Some(model)
}
