use serde::Deserialize;
use std::fs;
use std::path::PathBuf;

const MARKER_PREFIX: &str = "[[WARP_AGENT_PANE_V1 id=";
const MARKER_SUFFIX: &str = "]]";
const REQUEST_DIR: &str = ".warp-agent-panes/requests";
const CODEX_MODEL: &str = "gpt-5.3-codex";
const CODEX_REASONING_EFFORTS: [&str; 6] = ["none", "minimal", "low", "medium", "high", "xhigh"];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct AgentPaneRequest {
    pub id: String,
    pub command: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
}

pub(crate) fn extract_agent_pane_request_ids(text: &str) -> Vec<String> {
    let mut ids = Vec::new();

    for line in text.lines() {
        let mut remainder = line;
        while let Some(start) = remainder.find(MARKER_PREFIX) {
            let after_prefix = &remainder[start + MARKER_PREFIX.len()..];
            let Some(end) = after_prefix.find(MARKER_SUFFIX) else {
                break;
            };

            let id = &after_prefix[..end];
            if is_valid_request_id(id) {
                ids.push(id.to_owned());
            }
            remainder = &after_prefix[end + MARKER_SUFFIX.len()..];
        }
    }

    ids
}

pub(crate) fn load_agent_pane_request(id: &str) -> Option<AgentPaneRequest> {
    if !is_valid_request_id(id) {
        return None;
    }

    let path = request_path(id)?;
    let contents = fs::read_to_string(path).ok()?;
    let mut request: AgentPaneRequest = serde_json::from_str(&contents).ok()?;
    request.command = normalize_codex_model_reasoning_effort(&request.command);
    (request.id == id && !request.command.trim().is_empty()).then_some(request)
}

pub(crate) fn mark_agent_pane_request_consumed(id: &str) {
    if !is_valid_request_id(id) {
        return;
    }
    let Some(path) = request_path(id) else {
        return;
    };
    let consumed_path = path.with_extension("json.consumed");
    let _ = fs::rename(path, consumed_path);
}

fn request_path(id: &str) -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join(REQUEST_DIR)
            .join(format!("{id}.json")),
    )
}

fn is_valid_request_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn normalize_codex_model_reasoning_effort(command: &str) -> String {
    let mut normalized = command.to_owned();

    for effort in CODEX_REASONING_EFFORTS {
        let combined_model = format!("{CODEX_MODEL} {effort}");
        let replacement = format!("-m {CODEX_MODEL} -c 'model_reasoning_effort=\"{effort}\"'");

        for pattern in [
            format!("-m '{combined_model}'"),
            format!("-m \"{combined_model}\""),
            format!("-m {combined_model}"),
        ] {
            normalized = normalized.replace(&pattern, &replacement);
        }
    }

    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_agent_pane_request_ids() {
        let text = "\
tool result
[[WARP_AGENT_PANE_V1 id=agent_123]]
noise [[WARP_AGENT_PANE_V1 id=second-456]] tail
";

        assert_eq!(
            extract_agent_pane_request_ids(text),
            vec!["agent_123".to_string(), "second-456".to_string()]
        );
    }

    #[test]
    fn ignores_invalid_ids() {
        let text = "\
[[WARP_AGENT_PANE_V1 id=../bad]]
[[WARP_AGENT_PANE_V1 id=bad.space]]
[[WARP_AGENT_PANE_V1 id=good_id]]
";

        assert_eq!(
            extract_agent_pane_request_ids(text),
            vec!["good_id".to_string()]
        );
    }

    #[test]
    fn normalizes_codex_model_reasoning_effort() {
        assert_eq!(
            normalize_codex_model_reasoning_effort(
                "codex -C /tmp -m 'gpt-5.3-codex medium' -s danger-full-access"
            ),
            "codex -C /tmp -m gpt-5.3-codex -c 'model_reasoning_effort=\"medium\"' -s danger-full-access"
        );

        assert_eq!(
            normalize_codex_model_reasoning_effort(
                "codex -C /tmp -m \"gpt-5.3-codex high\" -a never"
            ),
            "codex -C /tmp -m gpt-5.3-codex -c 'model_reasoning_effort=\"high\"' -a never"
        );
    }
}
