use crate::error::{PluginError, PluginResult};
use crate::manifest::{is_valid_segment, PluginHealth, PluginManifest};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub use crate::principal::{CallerPrincipalKind, McpProfile, McpToolBinding, PluginCaller};

/// Canonical unified HTTP/MCP API discovery protocol identifier (`rena-api/1`).
pub const API_PROTOCOL_V1: &str = "rena-api/1";

/// Access-control operation tier declared by every registered plugin endpoint/tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiOp {
    Read,
    Write,
    Admin,
}

/// Supported HTTP verbs for dynamic GVR routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpVerb {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl HttpVerb {
    /// Returns the uppercase HTTP method token.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

impl TryFrom<&str> for HttpVerb {
    type Error = PluginError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl core::str::FromStr for HttpVerb {
    type Err = PluginError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_uppercase().as_str() {
            "GET" => Ok(Self::Get),
            "POST" => Ok(Self::Post),
            "PUT" => Ok(Self::Put),
            "PATCH" => Ok(Self::Patch),
            "DELETE" => Ok(Self::Delete),
            other => Err(PluginError::BadRequest(format!(
                "unsupported http method '{other}'"
            ))),
        }
    }
}

/// Dataset routing mode allowed for a registered API resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceScope {
    Global,
    Dataset,
    Both,
}

impl ResourceScope {
    /// Returns `true` when this resource permits explicit `/datasets/{dataset}` or root binding.
    pub fn allows(&self, dataset_bound: bool) -> bool {
        match self {
            Self::Global => !dataset_bound,
            Self::Dataset => dataset_bound,
            Self::Both => true,
        }
    }

    /// Returns `true` when requests targeting this resource bind to a [`Dataset`].
    pub fn binds_dataset(self) -> bool {
        matches!(self, Self::Dataset | Self::Both)
    }
}

/// Transport channel through which a plugin request arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestTransport {
    Http,
    Mcp,
}

/// Structured MCP tool specification paired with an HTTP operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: serde_json::Value,
}

impl McpToolSpec {
    /// Validates the MCP tool name (`^[a-zA-Z0-9_-]{1,64}$`) and JSON Object input schema.
    pub fn validate(&self) -> PluginResult<()> {
        if !is_valid_mcp_tool_name(&self.name) {
            return Err(PluginError::InvalidOperation(format!(
                "invalid mcp tool name '{}': expected '^[a-zA-Z0-9_-]{{1,64}}$'",
                self.name
            )));
        }
        if self.description.trim().is_empty() {
            return Err(PluginError::InvalidOperation(format!(
                "mcp tool '{}' description must be non-empty",
                self.name
            )));
        }
        let Some(obj) = self.input_schema.as_object() else {
            return Err(PluginError::InvalidOperation(format!(
                "mcp tool '{}' input_schema must be a JSON object",
                self.name
            )));
        };
        if obj.get("type").and_then(|v| v.as_str()) != Some("object") {
            return Err(PluginError::InvalidOperation(format!(
                "mcp tool '{}' input_schema must declare \"type\": \"object\"",
                self.name
            )));
        }
        Ok(())
    }
}

/// Checks whether a tool name satisfies the MCP identifier charset (`^[a-zA-Z0-9_-]{1,64}$`).
pub fn is_valid_mcp_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Parsed template segment used for precedence ranking and parameter capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathSegment {
    Static(String),
    Param(String),
    ParamAction { param: String, action: String },
}

/// Single HTTP operation (and optional paired MCP tool) exposed by a resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationSpec {
    pub id: String,
    pub resource: String,
    pub http_method: HttpVerb,
    pub path_template: String,
    pub op: ApiOp,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp_tool: Option<McpToolSpec>,
}

impl OperationSpec {
    /// Validates operation identifiers, ACL verb, path template syntax, and optional MCP schema.
    pub fn validate(&self, resource_name: &str) -> PluginResult<Vec<PathSegment>> {
        if !is_valid_operation_id(&self.id) {
            return Err(PluginError::InvalidOperation(format!(
                "invalid operation id '{}'",
                self.id
            )));
        }
        if self.resource != resource_name {
            return Err(PluginError::InvalidOperation(format!(
                "operation '{}' resource '{}' does not match parent resource '{}'",
                self.id, self.resource, resource_name
            )));
        }
        if self.summary.trim().is_empty() {
            return Err(PluginError::InvalidOperation(format!(
                "operation '{}' summary must be non-empty",
                self.id
            )));
        }
        let segments = parse_path_template(&self.path_template)?;
        if let Some(tool) = &self.mcp_tool {
            tool.validate()?;
        }
        Ok(segments)
    }
}

/// GVR resource definition exposed by an [`crate::ApiExtensionPlugin`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceSpec {
    pub name: String,
    pub singular: String,
    pub scope: ResourceScope,
    pub summary: String,
    #[serde(default)]
    pub subresources: Vec<String>,
    pub operations: Vec<OperationSpec>,
}

impl ResourceSpec {
    /// Validates resource metadata, subresource names, and all declared operations.
    pub fn validate(&self) -> PluginResult<()> {
        if !is_valid_segment(&self.name) {
            return Err(PluginError::InvalidOperation(format!(
                "invalid resource name '{}'",
                self.name
            )));
        }
        if !is_valid_segment(&self.singular) {
            return Err(PluginError::InvalidOperation(format!(
                "invalid resource singular '{}'",
                self.singular
            )));
        }
        if self.summary.trim().is_empty() {
            return Err(PluginError::InvalidOperation(format!(
                "resource '{}' summary must be non-empty",
                self.name
            )));
        }
        for sub in &self.subresources {
            if sub.trim().is_empty() || sub.contains("..") {
                return Err(PluginError::InvalidOperation(format!(
                    "resource '{}' has invalid subresource '{}'",
                    self.name, sub
                )));
            }
        }
        if self.operations.is_empty() {
            return Err(PluginError::InvalidOperation(format!(
                "resource '{}' must declare at least one operation",
                self.name
            )));
        }
        for op in &self.operations {
            op.validate(&self.name)?;
        }
        Ok(())
    }
}

/// Transport-agnostic request envelope passed to [`crate::ApiExtensionPlugin::handle`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginRequest {
    pub operation_id: String,
    pub group: String,
    pub version: String,
    pub resource: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset: Option<String>,
    pub http_method: HttpVerb,
    pub path: String,
    #[serde(default)]
    pub path_params: BTreeMap<String, String>,
    #[serde(default)]
    pub query_params: BTreeMap<String, String>,
    #[serde(default)]
    pub body: serde_json::Value,
    pub caller: PluginCaller,
    pub transport: RequestTransport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Whitelisted lowercase HTTP request headers (`if-match`, `if-none-match`, `accept`, `x-request-id`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

/// Unified response envelope returned by [`crate::ApiExtensionPlugin::handle`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginResponse {
    pub status: u16,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    pub body: serde_json::Value,
}

impl PluginResponse {
    /// Builds a `200 OK` JSON response.
    pub fn ok(body: serde_json::Value) -> Self {
        Self {
            status: 200,
            headers: BTreeMap::new(),
            body,
        }
    }

    /// Builds a `201 Created` JSON response.
    pub fn created(body: serde_json::Value) -> Self {
        Self {
            status: 201,
            headers: BTreeMap::new(),
            body,
        }
    }

    /// Builds a standard Rena JSON error envelope (`{"error":{"code","message","status","details"}}`).
    pub fn error(
        status: u16,
        code: impl Into<String>,
        message: impl Into<String>,
        details: Option<serde_json::Value>,
    ) -> Self {
        let mut err_obj = serde_json::Map::new();
        err_obj.insert("code".into(), serde_json::Value::String(code.into()));
        err_obj.insert("message".into(), serde_json::Value::String(message.into()));
        err_obj.insert("status".into(), serde_json::json!(status));
        if let Some(d) = details {
            err_obj.insert("details".into(), d);
        }
        Self {
            status,
            headers: BTreeMap::new(),
            body: serde_json::json!({ "error": err_obj }),
        }
    }
}

/// Plugin inventory entry returned by `GET /v1/plugins`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginInventoryEntry {
    pub manifest: PluginManifest,
    pub health: PluginHealth,
    pub api_resources_count: usize,
}

/// API group summary returned in `GET /v1/api`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiGroupSummary {
    pub group: String,
    pub versions: Vec<String>,
    pub preferred_version: String,
}

/// API version resource discovery response returned by `GET /v1/api/{group}/{version}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiVersionDiscovery {
    pub protocol: String,
    pub plugin_id: String,
    pub group: String,
    pub version: String,
    pub resources: Vec<ResourceSpec>,
}

/// Aggregated MCP tool entry published by `PluginRegistry::list_mcp_tools`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisteredMcpTool {
    pub plugin_id: String,
    pub group: String,
    pub version: String,
    pub resource: String,
    pub operation_id: String,
    pub op: ApiOp,
    pub spec: McpToolSpec,
    pub binding: McpToolBinding,
}

/// Parses and validates an operation `path_template`, returning typed path segments.
pub fn parse_path_template(template: &str) -> PluginResult<Vec<PathSegment>> {
    if !template.starts_with('/') {
        return Err(PluginError::InvalidOperation(format!(
            "path_template '{template}' must start with '/'"
        )));
    }
    if template == "/" {
        return Ok(Vec::new());
    }
    if template.ends_with('/') {
        return Err(PluginError::InvalidOperation(format!(
            "path_template '{template}' must not have a trailing '/'"
        )));
    }
    let mut parsed = Vec::new();
    let mut seen_params = BTreeSet::new();
    for raw_seg in template[1..].split('/') {
        if raw_seg.is_empty() || raw_seg == "." || raw_seg == ".." {
            return Err(PluginError::InvalidOperation(format!(
                "path_template '{template}' contains empty or traversal segment"
            )));
        }
        if let Some(inner) = raw_seg.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            if !is_valid_param_name(inner) {
                return Err(PluginError::InvalidOperation(format!(
                    "path_template '{template}' has invalid parameter placeholder '{{{inner}}}'"
                )));
            }
            if !seen_params.insert(inner.to_string()) {
                return Err(PluginError::InvalidOperation(format!(
                    "path_template '{template}' repeats parameter '{inner}'"
                )));
            }
            parsed.push(PathSegment::Param(inner.to_string()));
        } else if let Some((param, rest)) =
            raw_seg.strip_prefix('{').and_then(|s| s.split_once('}'))
        {
            let Some(action) = rest.strip_prefix(':') else {
                return Err(PluginError::InvalidOperation(format!(
                    "path_template '{template}' contains malformed brace segment '{raw_seg}'"
                )));
            };
            if !is_valid_param_name(param) || !is_valid_action_name(action) {
                return Err(PluginError::InvalidOperation(format!(
                    "path_template '{template}' has invalid param:action segment '{raw_seg}'"
                )));
            }
            if !seen_params.insert(param.to_string()) {
                return Err(PluginError::InvalidOperation(format!(
                    "path_template '{template}' repeats parameter '{param}'"
                )));
            }
            parsed.push(PathSegment::ParamAction {
                param: param.to_string(),
                action: action.to_string(),
            });
        } else {
            if raw_seg.contains('{') || raw_seg.contains('}') {
                return Err(PluginError::InvalidOperation(format!(
                    "path_template '{template}' contains malformed brace segment '{raw_seg}'"
                )));
            }
            parsed.push(PathSegment::Static(raw_seg.to_string()));
        }
    }
    Ok(parsed)
}

/// Matches a concrete relative path against a template, rejecting empty/`..`/traversal segments.
pub fn match_path_template(template: &str, actual_path: &str) -> Option<BTreeMap<String, String>> {
    let tpl_segments = parse_path_template(template).ok()?;
    let actual_segments = split_actual_path(actual_path)?;
    match_parsed_segments(&tpl_segments, &actual_segments)
}

pub(crate) fn split_actual_path(actual_path: &str) -> Option<Vec<&str>> {
    if !actual_path.starts_with('/') {
        return None;
    }
    if actual_path == "/" {
        return Some(Vec::new());
    }
    if actual_path.ends_with('/') {
        return None;
    }
    let mut out = Vec::new();
    for seg in actual_path[1..].split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return None;
        }
        out.push(seg);
    }
    Some(out)
}

pub(crate) fn match_parsed_segments(
    template: &[PathSegment],
    actual: &[&str],
) -> Option<BTreeMap<String, String>> {
    if template.len() != actual.len() {
        return None;
    }
    let mut params = BTreeMap::new();
    for (tpl, &act) in template.iter().zip(actual.iter()) {
        match tpl {
            PathSegment::Static(lit) => {
                if lit != act {
                    return None;
                }
            }
            PathSegment::Param(name) => {
                let decoded = decode_path_segment(act)?;
                params.insert(name.clone(), decoded);
            }
            PathSegment::ParamAction { param, action } => {
                let (raw_param, act_suffix) = act.rsplit_once(':')?;
                if act_suffix != action || raw_param.is_empty() {
                    return None;
                }
                let decoded = decode_path_segment(raw_param)?;
                params.insert(param.clone(), decoded);
            }
        }
    }
    Some(params)
}

fn is_valid_operation_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 128 {
        return false;
    }
    let bytes = id.as_bytes();
    bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
}

fn is_valid_param_name(name: &str) -> bool {
    let mut chars = name.bytes();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && chars.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn is_valid_action_name(action: &str) -> bool {
    !action.is_empty()
        && action
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn decode_path_segment(input: &str) -> Option<String> {
    if !input.contains('%') {
        return Some(input.to_string());
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = hex_digit(bytes[i + 1])?;
            let lo = hex_digit(bytes[i + 2])?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
