use std::collections::BTreeSet;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use zeron_rpc::{RpcError, methods};

use super::{ToolDef, Tools, parse};

pub(super) const CREATE_PLUGIN: &str = "create_plugin";
pub(super) const LIST_PLUGINS: &str = "list_plugins";
pub(super) const PLUGIN_STATUS: &str = "plugin_status";
pub(super) const INSTALL_PLUGIN: &str = "install_plugin";
pub(super) const UPDATE_PLUGIN: &str = "update_plugin";
pub(super) const EXPORT_PLUGIN: &str = "export_plugin";

const LIST_TIMEOUT: Duration = Duration::from_secs(5);
const FIRST_RETRY: Duration = Duration::from_millis(300);
const MAX_RETRY: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

impl From<ToolDef> for ListedTool {
    fn from(def: ToolDef) -> Self {
        Self {
            name: def.name.to_owned(),
            description: def.description.to_owned(),
            input_schema: def.input_schema,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
struct PluginTools {
    #[serde(default)]
    device: PluginDevice,
    #[serde(default)]
    tools: Vec<PluginTool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct PluginDevice {
    #[serde(default)]
    name: String,
}

#[derive(Debug, Clone, Deserialize)]
struct PluginTool {
    plugin: String,
    #[serde(default)]
    plugin_name: String,
    mcp_name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    input: Value,
}

impl PluginTools {
    fn names(&self) -> BTreeSet<String> {
        self.tools.iter().map(|t| t.mcp_name.clone()).collect()
    }

    fn listed(&self) -> Vec<ListedTool> {
        let device = match self.device.name.trim() {
            "" => "this device",
            name => name,
        };
        self.tools
            .iter()
            .map(|tool| {
                let plugin = match tool.plugin_name.trim() {
                    "" => tool.plugin.as_str(),
                    name => name,
                };
                let origin =
                    format!("(From the {plugin} plugin. Works while Zeron is open on {device}.)");
                let description = match tool.description.trim() {
                    "" => origin,
                    text => format!("{text} {origin}"),
                };
                ListedTool {
                    name: tool.mcp_name.clone(),
                    description,
                    input_schema: input_schema(&tool.input),
                }
            })
            .collect()
    }
}

fn input_schema(input: &Value) -> Value {
    match input {
        Value::Object(schema) => {
            let mut schema = schema.clone();
            schema
                .entry("type")
                .or_insert_with(|| Value::String("object".into()));
            Value::Object(schema)
        }
        _ => json!({ "type": "object", "properties": {} }),
    }
}

pub(crate) fn is_plugin_tool_name(name: &str) -> bool {
    let word = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    name.split_once("__")
        .is_some_and(|(plugin, tool)| word(plugin) && word(tool))
}

fn plain(error: RpcError) -> String {
    match error {
        RpcError::Failed(message) => message,
        RpcError::UnknownMethod(_) => {
            "This Zeron doesn't run plugins yet; update Zeron to use them.".into()
        }
        other => other.to_string(),
    }
}

pub(super) fn catalog() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: CREATE_PLUGIN,
            description: "Create a Zeron plugin on this device: a folder with a manifest (zeron-plugin.json), init.luau to edit, and zeron.luau, the SDK. Zeron signs it as yours and loads it, and re-signs and reloads it as you save; the person allows once, in Zeron, any permissions it asks for. `id` is lowercase letters, digits and dashes (2-40). `permissions` are what the plugin may do (ui.add, ui.change, ui.replace, profile.read, sessions.read, messages.read, account.email, files.read, panel.tabs, pages.add, github, github.write, navigate, compose, draft, network, clipboard, files, web, windows, tools, devices, native, commands: with a manifest `commands` list of programs it runs, as you). The reply links the authoring guide (`guide`): read it before writing.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "pattern": "^[a-z0-9][a-z0-9-]{1,39}$", "description": "Folder and manifest id, e.g. focus." },
                    "name": { "type": "string", "description": "Display name, e.g. Focus." },
                    "description": { "type": "string" },
                    "permissions": { "type": "array", "items": { "type": "string" } }
                },
                "required": ["id", "name"]
            }),
        },
        ToolDef {
            name: LIST_PLUGINS,
            description: "Zeron plugins on this device: id, name, status (on, off, pending review, tampered, broken), who made it, and its folder.",
            input_schema: json!({ "type": "object", "properties": {} }),
        },
        ToolDef {
            name: PLUGIN_STATUS,
            description: "Status of a Zeron plugin, its permissions, errors, services and agents on this device.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The plugin's id, from list_plugins." }
                },
                "required": ["id"]
            }),
        },
        ToolDef {
            name: INSTALL_PLUGIN,
            description: "Install someone's Zeron plugin from a .zeron-plugin file (`path`) or a link (`url`): a link to a .zeron-plugin file, a GitHub release (…/releases/latest or …/releases/tag/<tag>, its .zeron-plugin asset), or a git repository (owner/repo, its GitHub page, …/tree/<branch>/<folder>, or any https git URL; `ref` a branch or tag, `folder` where the plugin is in it). Zeron checks the signature over every file first: an unsigned or changed plugin is refused. Whatever you install waits for the person to allow it in Zeron's window, which shows who signed it and what it asks: you can't allow it for them (`waiting` says so). Installing over a plugin already installed is an update, and only when the same key signed both.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "A .zeron-plugin file's full path." },
                    "url": { "type": "string", "description": "A package link, a GitHub release, or a git repository (https)." },
                    "ref": { "type": "string", "description": "With a git repository: the branch or tag (default its default branch)." },
                    "folder": { "type": "string", "description": "With a git repository: the plugin's folder in it (default the top)." }
                }
            }),
        },
        ToolDef {
            name: UPDATE_PLUGIN,
            description: "Check whether a plugin installed from someone else has a newer version at the source it came from (its file, link, release or repository): its version and what it changes in what the plugin asks (`added`, `removed`); without an id, check every installed plugin. Installing an update is the person's, in Zeron (Settings → Plugins): you can't update it for them, so tell them what you found.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The plugin's id, from list_plugins; without one, every installed plugin." },
                    "check": { "type": "boolean", "description": "Kept for older callers: this tool only ever checks." }
                }
            }),
        },
        ToolDef {
            name: EXPORT_PLUGIN,
            description: "Share a Zeron plugin: save it as one signed .zeron-plugin file that anyone can install (install_plugin, or Settings → Plugins), e.g. to attach to a GitHub release. Your own plugin is signed again first, so the file matches its folder as it is now; someone else's keeps their signature. It's saved in Zeron's plugin-exports folder as <id>-<version>.zeron-plugin (an earlier export of that version there is replaced). Returns the file's `path` and its size in `bytes`. To save it somewhere else, the person runs `zeron plugin export <id> --to <path>`.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The plugin's id, from list_plugins." }
                },
                "required": ["id"]
            }),
        },
    ]
}

#[derive(Deserialize)]
struct CreatePluginArgs {
    id: String,
    name: String,
    description: Option<String>,
    permissions: Option<Vec<String>>,
}

#[derive(Default)]
pub(super) struct PluginState {
    advertised: std::sync::Mutex<Option<BTreeSet<String>>>,
}

impl PluginState {
    fn advertise(&self, names: BTreeSet<String>) -> bool {
        let mut advertised = self.advertised.lock().unwrap_or_else(|e| e.into_inner());
        advertised
            .replace(names.clone())
            .is_some_and(|before| before != names)
    }
}

impl Tools {
    pub async fn list_all(&self) -> Vec<ListedTool> {
        let mut tools: Vec<ListedTool> = self.list().into_iter().map(ListedTool::from).collect();
        let reply = tokio::time::timeout(
            LIST_TIMEOUT,
            self.zeron.call_rpc(methods::LIST_PLUGIN_TOOLS, json!({})),
        )
        .await;
        match reply {
            Ok(Ok(value)) => match serde_json::from_value::<PluginTools>(value) {
                Ok(plugins) => {
                    self.plugins.advertise(plugins.names());
                    let taken: BTreeSet<String> = tools.iter().map(|t| t.name.clone()).collect();
                    tools.extend(
                        plugins
                            .listed()
                            .into_iter()
                            .filter(|tool| !taken.contains(&tool.name)),
                    );
                }
                Err(error) => tracing::warn!(%error, "mcp: unexpected ListPluginTools reply"),
            },
            Ok(Err(error)) => tracing::debug!(%error, "mcp: no plugin tools"),
            Err(_) => tracing::warn!("mcp: ListPluginTools timed out; listing static tools only"),
        }
        tools
    }

    pub async fn watch_plugin_tools(&self, changed: mpsc::Sender<()>) {
        let mut retry = FIRST_RETRY;
        loop {
            match self
                .zeron
                .subscribe_checked(methods::WATCH_PLUGIN_TOOLS, json!({}))
                .await
            {
                Ok(mut stream) => {
                    retry = FIRST_RETRY;
                    while let Some(item) = stream.recv().await {
                        let names = match serde_json::from_value::<PluginTools>(item) {
                            Ok(plugins) => plugins.names(),
                            Err(error) => {
                                tracing::warn!(%error, "mcp: unexpected WatchPluginTools item");
                                continue;
                            }
                        };
                        if self.plugins.advertise(names) && changed.send(()).await.is_err() {
                            return;
                        }
                    }
                }
                Err(RpcError::UnknownMethod(_)) => return,
                Err(error) => tracing::debug!(%error, "mcp: WatchPluginTools unavailable"),
            }
            if changed.is_closed() {
                return;
            }
            tokio::time::sleep(retry).await;
            retry = (retry * 2).min(MAX_RETRY);
        }
    }

    pub(super) async fn call_plugin_tool(&self, name: &str, args: Value) -> Result<Value, String> {
        let mut params = json!({ "mcp_name": name, "args": args });
        if let Some(chat) = &self.zeron.origin().chat_id {
            params["chatId"] = json!(chat);
        }
        let reply = self
            .zeron
            .call_rpc(methods::CALL_PLUGIN_TOOL, params)
            .await
            .map_err(plain)?;
        if reply.get("ok").and_then(Value::as_bool) == Some(false) {
            return Err(reply
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("The plugin tool failed")
                .to_owned());
        }
        Ok(reply.get("value").cloned().unwrap_or(Value::Null))
    }

    pub(super) async fn create_plugin(&self, args: Value) -> Result<Value, String> {
        let args: CreatePluginArgs = parse(args)?;
        let mut params = json!({ "id": args.id, "name": args.name });
        if let Some(description) = args.description {
            params["description"] = json!(description);
        }
        if let Some(permissions) = args.permissions {
            params["permissions"] = json!(permissions);
        }
        let item = self
            .zeron
            .call_rpc(methods::NEW_PLUGIN, params)
            .await
            .map_err(plain)?;
        let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        let dir = item.get("dir").and_then(Value::as_str).unwrap_or_default();
        let mut reply = json!({
            "id": id,
            "dir": dir,
            "files": scaffold_files(dir).await,
            "status": item.get("status"),
            "hint": format!(
                "Edit {dir}/init.luau; Zeron re-signs and reloads it as you save. Use {dir}/zeron.luau's helpers."
            ),
        });
        if let Some(guide) = item.get("guide").and_then(Value::as_str) {
            reply["guide"] = json!(guide);
            reply["guide_summary"] = item.get("guide_summary").cloned().unwrap_or(Value::Null);
            reply["hint"] = json!(format!(
                "Read {guide} first (how to write a plugin, with examples). Then edit {dir}/init.luau; Zeron re-signs and reloads it as you save. Check its permissions and services with plugin_status."
            ));
        }
        Ok(reply)
    }

    pub(super) async fn list_plugins(&self) -> Result<Value, String> {
        let reply = self
            .zeron
            .call_rpc(methods::LIST_PLUGINS, json!({}))
            .await
            .map_err(plain)?;
        let plugins = reply
            .get("plugins")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|p| {
                let mut out = json!({
                    "id": p.get("id"),
                    "name": p.get("name"),
                    "status": p.get("status"),
                    "author": p.get("author"),
                    "dir": p.get("dir"),
                });
                for key in ["source", "update"] {
                    if let Some(value) = p.get(key).filter(|v| !v.is_null()) {
                        out[key] = value.clone();
                    }
                }
                out
            })
            .collect::<Vec<_>>();
        Ok(json!({ "plugins": plugins }))
    }

    pub(super) async fn plugin_status(&self, args: Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        struct Args {
            id: String,
        }
        let args: Args = parse(args)?;
        self.zeron
            .call_rpc(methods::PLUGIN_STATUS, json!({ "id": args.id }))
            .await
            .map_err(plain)
    }

    pub(super) async fn install_plugin(&self, args: Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        struct Args {
            path: Option<String>,
            url: Option<String>,
            #[serde(rename = "ref")]
            git_ref: Option<String>,
            folder: Option<String>,
        }
        let args: Args = parse(args)?;
        let given = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
        let params = match (given(args.path), given(args.url)) {
            (Some(path), None) => json!({ "path": path }),
            (None, Some(url)) => json!({ "url": url, "ref": given(args.git_ref), "folder": given(args.folder) }),
            _ => return Err("Give one of `path` (a .zeron-plugin file) or `url` (a link or repository).".into()),
        };
        let reply = self.zeron.call_rpc(methods::INSTALL_PLUGIN, params).await.map_err(plain)?;
        Ok(installed(reply))
    }

    pub(super) async fn update_plugin(&self, args: Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        struct Args {
            id: Option<String>,
            #[serde(default)]
            check: bool,
        }
        let args: Args = parse(args)?;
        let _ = args.check;
        let id = args.id.filter(|id| !id.trim().is_empty());
        let mut reply = self
            .zeron
            .call_rpc(methods::CHECK_PLUGIN_UPDATES, json!({ "id": id }))
            .await
            .map_err(plain)?;
        if reply["updates"].as_array().is_some_and(|u| !u.is_empty()) {
            reply["next"] = json!(
                "To install an update, the person updates the plugin in Zeron (Settings → Plugins); you can't update it for them. Tell them what you found."
            );
        }
        Ok(reply)
    }

    pub(super) async fn export_plugin(&self, args: Value) -> Result<Value, String> {
        #[derive(Deserialize)]
        struct Args {
            id: Option<String>,
        }
        let args: Args = parse(args)?;
        let Some(id) = args.id.filter(|id| !id.trim().is_empty()) else {
            return Err("Say which plugin: `id`, from list_plugins.".into());
        };
        let mut reply = self
            .zeron
            .call_rpc(methods::EXPORT_PLUGIN, json!({ "id": id.trim() }))
            .await
            .map_err(plain)?;
        if let Some(path) = reply["path"].as_str() {
            reply["next"] = json!(format!(
                "Attach {path} to a release, or send it: anyone installs it with install_plugin (or Settings → Plugins), and it waits for them to allow it."
            ));
        }
        Ok(reply)
    }

}

fn installed(reply: Value) -> Value {
    let plugin = &reply["plugin"];
    let mut out = json!({
        "id": plugin["id"],
        "name": plugin["name"],
        "version": plugin["version"],
        "status": plugin["status"],
        "author": plugin["author"],
        "update": reply["update"],
        "added": reply["added"],
        "removed": reply["removed"],
        "waiting": reply["waiting"],
    });
    if let Some(from) = reply.get("from") {
        out["from"] = from.clone();
    }
    if reply["waiting"] == json!(true) {
        out["next"] = json!(
            "It's waiting for the person to allow it in Zeron (a notice asks them, and Settings → Plugins shows who signed it and what it asks). Ask them to look; you can't allow it for them."
        );
    }
    out
}

async fn scaffold_files(dir: &str) -> Vec<String> {
    let mut files = Vec::new();
    if !dir.is_empty()
        && let Ok(mut entries) = tokio::fs::read_dir(dir).await
    {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_file = entry.file_type().await.is_ok_and(|t| t.is_file());
            if is_file && !name.starts_with('.') {
                files.push(name);
            }
        }
    }
    if files.is_empty() {
        files = ["init.luau", "zeron-plugin.json", "zeron.luau"]
            .map(str::to_owned)
            .to_vec();
    }
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zeron::{Origin, Zeron};
    use async_trait::async_trait;
    use futures::StreamExt;
    use std::sync::{Arc, Mutex};
    use zeron_rpc::{RpcReply, RpcService, memory_client};

    fn tools_reply(names: &[&str]) -> Value {
        json!({
            "device": { "id": "dev-local", "name": "Studio" },
            "tools": names.iter().map(|name| json!({
                "plugin": "word-count", "plugin_name": "Word Count", "tool": "count_words",
                "mcp_name": name, "description": "Count words in a text",
                "input": { "type": "object", "properties": { "text": { "type": "string" } }, "required": ["text"] },
                "open": true,
            })).collect::<Vec<_>>(),
        })
    }

    #[derive(Default)]
    struct Engine {
        calls: Mutex<Vec<(String, Value)>>,
        watch: Vec<Value>,
        call_error: Option<&'static str>,
        no_plugins: bool,
    }

    #[async_trait]
    impl RpcService for Engine {
        async fn handle(&self, method: &str, params: Value) -> Result<RpcReply, RpcError> {
            self.calls
                .lock()
                .unwrap()
                .push((method.to_owned(), params.clone()));
            if self.no_plugins {
                return Err(RpcError::UnknownMethod(method.into()));
            }
            Ok(match method {
                methods::LIST_PLUGIN_TOOLS => {
                    RpcReply::Value(tools_reply(&["word_count__count_words"]))
                }
                methods::WATCH_PLUGIN_TOOLS => RpcReply::Stream(
                    futures::stream::iter(self.watch.clone())
                        .chain(futures::stream::pending())
                        .boxed(),
                ),
                methods::CALL_PLUGIN_TOOL => match self.call_error {
                    Some(message) => return Err(RpcError::Failed(message.into())),
                    None => RpcReply::Value(json!({ "ok": true, "value": { "count": 3 } })),
                },
                methods::NEW_PLUGIN => RpcReply::Value(json!({
                    "id": params["id"], "name": params["name"], "dir": "/nowhere/plugins/focus",
                    "status": "on", "own": true,
                    "guide": "/nowhere/docs/plugins.md", "guide_summary": "How to write a Zeron plugin.",
                })),
                methods::LIST_PLUGINS => RpcReply::Value(json!({
                    "dirs": { "plugins": "/d/plugins", "templates": "/d/templates" },
                    "plugins": [{
                        "id": "focus", "name": "Focus", "version": "1.2.0", "dir": "/d/plugins/focus",
                        "status": "pending", "author": { "kind": "verified", "username": "ada" },
                        "hash": "abc", "permissions": ["ui.add"],
                    }],
                })),
                methods::INSTALL_PLUGIN => RpcReply::Value(json!({
                    "plugin": { "id": "focus", "name": "Focus", "version": "1.0.0", "status": "pending",
                                "author": { "kind": "verified", "username": "ada" } },
                    "update": false, "added": [], "removed": [], "waiting": true,
                })),
                methods::UPDATE_PLUGIN => RpcReply::Value(json!({
                    "plugin": { "id": params["id"], "name": "Focus", "version": "2.0.0", "status": "on",
                                "author": { "kind": "verified", "username": "ada" } },
                    "update": true, "from": "1.0.0", "added": [], "removed": ["links.open"], "waiting": false,
                })),
                methods::CHECK_PLUGIN_UPDATES => RpcReply::Value(json!({
                    "updates": [{ "id": "focus", "name": "Focus", "version": "2.0.0", "added": ["github"], "removed": [] }],
                    "errors": [],
                })),
                methods::EXPORT_PLUGIN => match params["id"].as_str() {
                    Some("nope") => return Err(RpcError::Failed("There's no plugin nope".into())),
                    id => RpcReply::Value(json!({
                        "path": format!("/d/plugin-exports/{}-1.0.0.zeron-plugin", id.unwrap_or_default()), "bytes": 2048,
                    })),
                },
                methods::PLUGIN_STATUS => RpcReply::Value(json!({
                    "id": params["id"], "status": "on", "service": {"running": true}
                })),
                other => return Err(RpcError::UnknownMethod(other.into())),
            })
        }
    }

    fn last_call(engine: &Engine) -> (String, Value) {
        engine.calls.lock().unwrap().last().unwrap().clone()
    }

    #[tokio::test]
    async fn no_tools_or_snapshots_for_the_retired_window_host() {
        let engine = Arc::new(Engine::default());
        let tools = tools_for(engine.clone(), None);
        let catalog = super::super::catalog();
        for name in [
            "list_templates", "create_template", "use_template", "template_status",
            "delete_template", "export_template", "import_template", "describe_app", "describe_elements",
        ] {
            assert!(!catalog.iter().any(|d| d.name == name), "{name}");
            assert!(tools.call(name, json!({})).await.is_err(), "{name}");
        }
        let status = catalog.iter().find(|d| d.name == PLUGIN_STATUS).unwrap();
        assert!(status.input_schema["properties"].get("snapshot").is_none());
        assert!(engine.calls.lock().unwrap().iter().all(|(method, _)| method == methods::LIST_PLUGIN_TOOLS));
    }

    fn tools_for(engine: Arc<Engine>, chat: Option<&str>) -> Tools {
        let origin = Origin {
            chat_id: chat.map(str::to_owned),
            ..Origin::default()
        };
        Tools::new(Arc::new(Zeron::with_client(memory_client(engine), origin)))
    }

    #[test]
    fn plugin_tool_names_are_told_apart_from_static_ones() {
        assert!(is_plugin_tool_name("word_count__count_words"));
        assert!(!is_plugin_tool_name("list_plugins"));
        assert!(!is_plugin_tool_name("__count"));
        assert!(!is_plugin_tool_name("Word__count"));
        for def in super::super::catalog() {
            assert!(!is_plugin_tool_name(def.name), "{}", def.name);
        }
    }

    #[tokio::test]
    async fn tools_list_includes_plugin_tools() {
        let tools = tools_for(Arc::new(Engine::default()), Some("chat-1"));
        let listed = tools.list_all().await;
        assert!(listed.iter().any(|t| t.name == "whoami"));
        assert!(listed.iter().any(|t| t.name == CREATE_PLUGIN));
        assert!(listed.iter().any(|t| t.name == LIST_PLUGINS));
        let plugin = listed
            .iter()
            .find(|t| t.name == "word_count__count_words")
            .expect("plugin tool listed");
        assert_eq!(
            plugin.description,
            "Count words in a text (From the Word Count plugin. Works while Zeron is open on Studio.)"
        );
        assert_eq!(plugin.input_schema["required"], json!(["text"]));
        assert_eq!(listed.len(), tools.list().len() + 1);
    }

    #[tokio::test]
    async fn an_engine_without_plugins_lists_the_static_tools() {
        let tools = tools_for(
            Arc::new(Engine {
                no_plugins: true,
                ..Engine::default()
            }),
            None,
        );
        assert_eq!(tools.list_all().await.len(), tools.list().len());
    }

    #[tokio::test]
    async fn a_plugin_tool_call_forwards_with_the_chat() {
        let engine = Arc::new(Engine::default());
        let tools = tools_for(engine.clone(), Some("chat-1"));
        let value = tools
            .call("word_count__count_words", json!({ "text": "a b c" }))
            .await
            .unwrap();
        assert_eq!(value, json!({ "count": 3 }));
        let calls = engine.calls.lock().unwrap();
        let (method, params) = calls.last().unwrap();
        assert_eq!(method, methods::CALL_PLUGIN_TOOL);
        assert_eq!(
            params,
            &json!({
                "mcp_name": "word_count__count_words",
                "args": { "text": "a b c" },
                "chatId": "chat-1",
            })
        );
    }

    #[tokio::test]
    async fn a_plugin_tool_error_is_the_engine_message_and_an_is_error_result() {
        let engine = Arc::new(Engine {
            call_error: Some("Open Zeron on Studio to use count_words"),
            ..Engine::default()
        });
        let tools = tools_for(engine, None);
        assert_eq!(
            tools
                .call("word_count__count_words", json!({}))
                .await
                .unwrap_err(),
            "Open Zeron on Studio to use count_words"
        );
        let reply = crate::jsonrpc::handle_request(
            &tools,
            json!(7),
            "tools/call",
            json!({ "name": "word_count__count_words", "arguments": {} }),
        )
        .await;
        assert_eq!(reply["result"]["isError"], true);
        assert_eq!(
            reply["result"]["content"][0]["text"],
            "Open Zeron on Studio to use count_words"
        );
    }

    #[tokio::test]
    async fn create_plugin_and_list_plugins_forward() {
        let engine = Arc::new(Engine::default());
        let tools = tools_for(engine.clone(), None);
        let created = tools
            .call(
                CREATE_PLUGIN,
                json!({ "id": "focus", "name": "Focus", "permissions": ["ui.add"] }),
            )
            .await
            .unwrap();
        assert_eq!(created["id"], "focus");
        assert_eq!(created["dir"], "/nowhere/plugins/focus");
        assert_eq!(
            created["files"],
            json!(["init.luau", "zeron-plugin.json", "zeron.luau"])
        );
        assert_eq!(
            created["hint"],
            "Read /nowhere/docs/plugins.md first (how to write a plugin, with examples). Then edit /nowhere/plugins/focus/init.luau; Zeron re-signs and reloads it as you save. Check its permissions and services with plugin_status."
        );
        assert_eq!(created["guide"], "/nowhere/docs/plugins.md");
        {
            let calls = engine.calls.lock().unwrap();
            let (method, params) = calls.last().unwrap();
            assert_eq!(method, methods::NEW_PLUGIN);
            assert_eq!(
                params,
                &json!({ "id": "focus", "name": "Focus", "permissions": ["ui.add"] })
            );
        }
        let listed = tools.call(LIST_PLUGINS, json!({})).await.unwrap();
        assert_eq!(
            listed,
            json!({ "plugins": [{
                "id": "focus", "name": "Focus", "status": "pending",
                "author": { "kind": "verified", "username": "ada" }, "dir": "/d/plugins/focus",
            }] })
        );
        assert_eq!(
            engine.calls.lock().unwrap().last().unwrap().0,
            methods::LIST_PLUGINS
        );
        let status = tools.call(PLUGIN_STATUS, json!({ "id": "focus" })).await.unwrap();
        assert_eq!(status["service"]["running"], true);
        assert_eq!(last_call(&engine), (methods::PLUGIN_STATUS.to_owned(), json!({ "id": "focus" })));
    }

    #[tokio::test]
    async fn install_and_update_plugin_leave_consent_to_the_person() {
        let engine = Arc::new(Engine::default());
        let tools = tools_for(engine.clone(), None);
        let installed = tools
            .call(INSTALL_PLUGIN, json!({ "url": "ada/focus", "ref": "v1", "folder": " " }))
            .await
            .unwrap();
        assert_eq!(
            last_call(&engine),
            (methods::INSTALL_PLUGIN.to_owned(), json!({ "url": "ada/focus", "ref": "v1", "folder": null }))
        );
        assert_eq!((installed["status"].as_str(), installed["waiting"].as_bool()), (Some("pending"), Some(true)));
        assert!(installed["next"].as_str().unwrap().contains("can't allow it for them"));
        tools.call(INSTALL_PLUGIN, json!({ "path": "/x/focus.zeron-plugin" })).await.unwrap();
        assert_eq!(last_call(&engine), (methods::INSTALL_PLUGIN.to_owned(), json!({ "path": "/x/focus.zeron-plugin" })));
        assert!(tools.call(INSTALL_PLUGIN, json!({})).await.unwrap_err().contains("`path`"));
        assert!(tools.call(INSTALL_PLUGIN, json!({ "path": "/a", "url": "b/c" })).await.unwrap_err().contains("one of"));

        let checked = tools.call(UPDATE_PLUGIN, json!({ "check": true })).await.unwrap();
        assert_eq!(checked["updates"][0]["added"], json!(["github"]));
        assert_eq!(last_call(&engine), (methods::CHECK_PLUGIN_UPDATES.to_owned(), json!({ "id": null })));
        let updated = tools.call(UPDATE_PLUGIN, json!({ "id": "focus" })).await.unwrap();
        assert_eq!(updated["updates"][0]["version"], "2.0.0");
        assert!(updated["next"].as_str().unwrap().contains("can't update it for them"));
        assert_eq!(last_call(&engine), (methods::CHECK_PLUGIN_UPDATES.to_owned(), json!({ "id": "focus" })));
        tools.call(UPDATE_PLUGIN, json!({})).await.unwrap();
        assert!(
            engine.calls.lock().unwrap().iter().all(|(method, _)| method != methods::UPDATE_PLUGIN),
            "the tool never installs an update"
        );
    }

    #[tokio::test]
    async fn export_plugin_saves_to_the_exports_folder_only() {
        let engine = Arc::new(Engine::default());
        let tools = tools_for(engine.clone(), None);
        let exported = tools
            .call(EXPORT_PLUGIN, json!({ "id": "focus", "to": "/Users/x/.ssh/x.zeron-plugin" }))
            .await
            .unwrap();
        assert_eq!(exported["path"], "/d/plugin-exports/focus-1.0.0.zeron-plugin");
        assert_eq!(exported["bytes"], 2048);
        assert!(exported["next"].as_str().unwrap().contains("install_plugin"));
        assert_eq!(last_call(&engine), (methods::EXPORT_PLUGIN.to_owned(), json!({ "id": "focus" })));
        assert_eq!(
            tools.call(EXPORT_PLUGIN, json!({ "id": "nope" })).await.unwrap_err(),
            "There's no plugin nope"
        );
        let before = engine.calls.lock().unwrap().len();
        for args in [json!({}), json!({ "id": " " })] {
            assert!(tools.call(EXPORT_PLUGIN, args).await.unwrap_err().contains("`id`"));
        }
        assert_eq!(engine.calls.lock().unwrap().len(), before);
        let catalog = super::super::catalog();
        let def = catalog.iter().find(|d| d.name == EXPORT_PLUGIN).unwrap();
        assert_eq!(def.input_schema["required"], json!(["id"]));
        assert!(def.input_schema["properties"].get("to").is_none());
        assert!(def.description.contains(".zeron-plugin"));
    }

    #[tokio::test]
    async fn create_plugin_lists_the_folder_it_made() {
        let dir = tempfile::tempdir().unwrap();
        for file in ["zeron-plugin.json", "init.luau", "zeron.luau", ".hidden"] {
            std::fs::write(dir.path().join(file), "").unwrap();
        }
        std::fs::create_dir(dir.path().join("lib")).unwrap();
        assert_eq!(
            scaffold_files(dir.path().to_str().unwrap()).await,
            vec!["init.luau", "zeron-plugin.json", "zeron.luau"]
        );
    }

    #[tokio::test]
    async fn the_watch_says_changed_only_when_the_names_change() {
        let engine = Arc::new(Engine {
            watch: vec![
                tools_reply(&["a__one"]),
                tools_reply(&["a__one"]),
                tools_reply(&["a__one", "b__two"]),
            ],
            ..Engine::default()
        });
        let tools = Arc::new(tools_for(engine, None));
        let (tx, mut rx) = mpsc::channel(8);
        let watch = tokio::spawn({
            let tools = tools.clone();
            async move { tools.watch_plugin_tools(tx).await }
        });
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("a change in time")
            .expect("one change");
        assert!(
            tokio::time::timeout(Duration::from_millis(200), rx.recv())
                .await
                .is_err(),
            "exactly one change"
        );
        watch.abort();
    }

    #[tokio::test]
    async fn the_watch_stops_on_an_engine_without_plugins() {
        let tools = tools_for(
            Arc::new(Engine {
                no_plugins: true,
                ..Engine::default()
            }),
            None,
        );
        let (tx, _rx) = mpsc::channel(1);
        tokio::time::timeout(Duration::from_secs(5), tools.watch_plugin_tools(tx))
            .await
            .expect("returns at once");
    }
}
