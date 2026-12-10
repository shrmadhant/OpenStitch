//! The AI prompt inside the editor: the person types a request, picks an
//! agent (Claude Code, Codex or a custom command) and the agent's command-line
//! program is started directly (no shell). It reaches the open window through
//! `openstitch --mcp` and the live link, and what it prints is shown as it
//! works.

use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// Lines of agent output kept in the panel.
pub const MAX_LINES: usize = 2000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AgentKind {
    Claude,
    Codex,
    Antigravity,
    Custom,
}

pub const KINDS: [AgentKind; 4] = [AgentKind::Claude, AgentKind::Codex, AgentKind::Antigravity, AgentKind::Custom];

impl AgentKind {
    pub fn key(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Antigravity => "antigravity",
            AgentKind::Custom => "personalizado",
        }
    }

    pub fn from_key(k: &str) -> AgentKind {
        KINDS.into_iter().find(|a| a.key() == k).unwrap_or(AgentKind::Claude)
    }

    pub fn label(self) -> &'static str {
        match self {
            AgentKind::Claude => "Claude Code",
            AgentKind::Codex => "Codex",
            AgentKind::Antigravity => "Antigravity",
            AgentKind::Custom => "Comando personalizado",
        }
    }

    /// Antigravity is an editor with no command-line mode for one request:
    /// it connects through its own MCP settings instead.
    pub fn runs_here(self) -> bool {
        self != AgentKind::Antigravity
    }

    /// The command line used unless the person changes it. Words are split
    /// like a shell would (quotes keep spaces); placeholders are filled per
    /// word, so a prompt with spaces stays one argument.
    pub fn default_template(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude -p {prompt} --mcp-config {mcp_config} --strict-mcp-config --allowedTools mcp__openstitch --output-format stream-json --verbose",
            AgentKind::Codex => "codex exec --skip-git-repo-check -c mcp_servers.openstitch.command={openstitch} -c 'mcp_servers.openstitch.args=[\"--mcp\"]' {prompt}",
            AgentKind::Antigravity => "",
            AgentKind::Custom => "",
        }
    }

    /// The command line for a follow-up request in the same conversation
    /// ({sessao} is the conversation id the agent reported on the first run).
    pub fn default_continue(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude -p {prompt} --resume {sessao} --mcp-config {mcp_config} --strict-mcp-config --allowedTools mcp__openstitch --output-format stream-json --verbose",
            AgentKind::Codex => "codex exec resume --skip-git-repo-check -c mcp_servers.openstitch.command={openstitch} -c 'mcp_servers.openstitch.args=[\"--mcp\"]' {sessao} {prompt}",
            AgentKind::Antigravity => "",
            AgentKind::Custom => "",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            AgentKind::Claude => "Usa o programa \"claude\" (Claude Code) já instalado e com login feito.",
            AgentKind::Codex => "Usa o programa \"codex\" (Codex CLI) já instalado e com login feito.",
            AgentKind::Antigravity => "O Antigravity não tem modo de linha de comando para um pedido só. Ligue o OpenStitch nas configurações de MCP dele (veja docs/AGENTES.md) e converse por lá; com \"Permitir agente de IA\" ligado, o que ele fizer aparece aqui.",
            AgentKind::Custom => "Qualquer programa: escreva a linha de comando usando {prompt}, {openstitch}, {mcp_config} e, para continuar a conversa, {sessao}.",
        }
    }
}

/// Split a command line into words: spaces separate, single or double quotes
/// keep spaces, a backslash escapes the next character (outside single quotes).
pub fn split_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => cur.push(c),
            (_, '\\') => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
                has = true;
            }
            (None, '\'' | '"') => {
                quote = Some(c);
                has = true;
            }
            (None, c) if c.is_whitespace() => {
                if has || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                has = false;
            }
            (_, c) => cur.push(c),
        }
    }
    if has || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The words of a template with its placeholders filled in.
/// The prompt goes in last, so text the person typed is never read as a placeholder.
pub fn fill(template: &str, prompt: &str, openstitch: &str, mcp_config: &str, session: &str) -> Vec<String> {
    split_words(template)
        .into_iter()
        .map(|w| w.replace("{sessao}", session).replace("{openstitch}", openstitch).replace("{mcp_config}", mcp_config).replace("{prompt}", prompt))
        .collect()
}

/// The conversation id an agent reports: Claude puts "session_id" in its
/// events; Codex prints "session id: <id>" at the start.
pub fn session_of(line: &str) -> Option<String> {
    let t = line.trim();
    if t.starts_with('{') {
        let v: Value = serde_json::from_str(t).ok()?;
        return v.get("session_id").and_then(|s| s.as_str()).filter(|s| !s.is_empty()).map(String::from);
    }
    let rest = t.strip_prefix("session id:")?.trim();
    (!rest.is_empty() && !rest.contains(' ')).then(|| rest.to_string())
}

/// Where a program would be found: the path itself when it has a slash,
/// otherwise the first match on the PATH.
pub fn find_program(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let is_exec = |p: &Path| {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    };
    if name.contains('/') {
        let p = PathBuf::from(name);
        return is_exec(&p).then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| is_exec(p))
}

/// This program's own path, for the agent to start `openstitch --mcp`.
pub fn self_path() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "openstitch".into())
}

/// Write the small MCP settings file agents read ({mcp_config}) into the
/// user's private runtime folder.
pub fn write_mcp_config(openstitch: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir);
    let user = std::env::var("USER").unwrap_or_else(|_| "usuario".into());
    let f = dir.join(format!("openstitch-mcp-{user}.json"));
    let v = serde_json::json!({"mcpServers": {"openstitch": {"command": openstitch, "args": ["--mcp"]}}});
    std::fs::write(&f, serde_json::to_string_pretty(&v).unwrap_or_default())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600));
    }
    Ok(f)
}

/// A short note put before the person's request so the agent knows where it is.
pub fn with_context(prompt: &str) -> String {
    format!(
        "Você está controlando o OpenStitch, um editor de bordados, pelas ferramentas do servidor MCP \"openstitch\". \
         A janela do editor está aberta e conectada: tudo o que você fizer aparece nela. Comece pela ferramenta \"ajuda\" \
         se não conhecer as ferramentas, confira o resultado com \"previa\" e responda em português. \
         Só as ferramentas do OpenStitch estão liberadas (não há terminal nem scripts); para tirar de uma peça a parte \
         coberta pelas de cima use \"recortar_sobreposicao\". A pessoa pode mandar novos pedidos nesta mesma conversa \
         para corrigir ou refinar.\n\nPedido: {prompt}"
    )
}

/// One line of output, made readable: Claude's stream-json events become
/// short lines; anything else is shown as printed.
pub fn readable(line: &str) -> Vec<String> {
    let t = line.trim_end();
    if !t.starts_with('{') {
        if t.contains("401 Unauthorized") || t.contains("Not logged in") || t.contains("Invalid API key") {
            return vec![t.to_string(), "✗ O agente está sem login nesta conta. Abra um terminal e entre (por exemplo: codex login, ou claude e depois /login).".to_string()];
        }
        return vec![t.to_string()];
    }
    let Ok(v) = serde_json::from_str::<Value>(t) else { return vec![t.to_string()] };
    let kind = v.get("type").and_then(|k| k.as_str()).unwrap_or("");
    let mut out = Vec::new();
    match kind {
        "system" => {
            if v.get("subtype").and_then(|s| s.as_str()) == Some("init") {
                let ok = v
                    .get("mcp_servers")
                    .and_then(|m| m.as_array())
                    .and_then(|a| a.iter().find(|s| s.get("name").and_then(|n| n.as_str()) == Some("openstitch")))
                    .and_then(|s| s.get("status").and_then(|x| x.as_str()))
                    .unwrap_or("?")
                    .to_string();
                out.push(format!("· agente iniciado (servidor openstitch: {ok})"));
            }
        }
        "assistant" => {
            for c in v.pointer("/message/content").and_then(|c| c.as_array()).into_iter().flatten() {
                match c.get("type").and_then(|x| x.as_str()) {
                    Some("text") => {
                        if let Some(s) = c.get("text").and_then(|x| x.as_str()) {
                            out.extend(s.lines().map(|l| l.to_string()));
                        }
                    }
                    Some("tool_use") => {
                        let name = c.get("name").and_then(|x| x.as_str()).unwrap_or("?");
                        if name == "ToolSearch" {
                            continue;
                        }
                        let short = name.strip_prefix("mcp__openstitch__").unwrap_or(name);
                        out.push(format!("▸ ferramenta: {short}"));
                    }
                    _ => {}
                }
            }
        }
        "user" => {
            for c in v.pointer("/message/content").and_then(|c| c.as_array()).into_iter().flatten() {
                if c.get("type").and_then(|x| x.as_str()) == Some("tool_result") && c.get("is_error").and_then(|x| x.as_bool()) == Some(true) {
                    let msg = match c.get("content") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Array(a)) => a.iter().filter_map(|x| x.get("text").and_then(|t| t.as_str())).collect::<Vec<_>>().join(" "),
                        _ => String::new(),
                    };
                    if msg.contains("requires approval") || msg.contains("permission") && msg.contains("denied") {
                        out.push("  ✗ recusado: o agente tentou usar um comando fora do OpenStitch (terminal/script). Pelo Assistente só as ferramentas do OpenStitch são liberadas, porque não há ninguém para aprovar outros comandos.".to_string());
                    } else {
                        out.push(format!("  ✗ {}", msg.chars().take(300).collect::<String>()));
                    }
                }
            }
        }
        "result" => {
            let err = v.get("is_error").and_then(|x| x.as_bool()).unwrap_or(false);
            let cost = v.get("total_cost_usd").and_then(|x| x.as_f64()).map(|c| format!(" · custo US$ {c:.3}")).unwrap_or_default();
            out.push(if err { format!("■ terminou com erro{cost}") } else { format!("■ pronto{cost}") });
        }
        _ => {}
    }
    out
}

/// A running agent: its output arrives on reader threads.
pub struct Job {
    child: Child,
    pub started: std::time::Instant,
}

impl Job {
    /// Start the program of `words` (no shell), its output going to `lines`.
    pub fn start(words: &[String], cwd: &Path, lines: Arc<Mutex<Vec<String>>>, session: Arc<Mutex<Option<String>>>, repaint: impl Fn() + Send + Sync + 'static) -> Result<Job, String> {
        let Some((prog, args)) = words.split_first() else { return Err("a linha de comando está vazia".into()) };
        let exe = find_program(prog).ok_or_else(|| format!("o programa \"{prog}\" não foi encontrado no PATH"))?;
        let mut cmd = Command::new(exe);
        cmd.args(args).current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // its own process group, so Parar also ends what it started
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().map_err(|e| format!("não foi possível iniciar \"{prog}\": {e}"))?;
        let repaint = Arc::new(repaint);
        let pipes: Vec<Box<dyn std::io::Read + Send>> = vec![
            Box::new(child.stdout.take().expect("piped stdout")),
            Box::new(child.stderr.take().expect("piped stderr")),
        ];
        for pipe in pipes {
            let lines = lines.clone();
            let session = session.clone();
            let repaint = repaint.clone();
            std::thread::spawn(move || {
                for l in BufReader::new(pipe).lines() {
                    let Ok(l) = l else { break };
                    if let Some(id) = session_of(&l) {
                        *session.lock().unwrap() = Some(id);
                    }
                    let shown = readable(&l);
                    if shown.is_empty() {
                        continue;
                    }
                    let mut v = lines.lock().unwrap();
                    for s in shown {
                        // a hint is given once
                        if !(s.starts_with("✗ O agente") && v.contains(&s)) {
                            v.push(s);
                        }
                    }
                    let n = v.len();
                    if n > MAX_LINES {
                        v.drain(..n - MAX_LINES);
                    }
                    drop(v);
                    repaint();
                }
            });
        }
        Ok(Job { child, started: std::time::Instant::now() })
    }

    /// Exit code once it has finished.
    pub fn finished(&mut self) -> Option<Option<i32>> {
        self.child.try_wait().ok().flatten().map(|s| s.code())
    }

    pub fn stop(&mut self) {
        #[cfg(unix)]
        {
            let pid = self.child.id();
            let _ = Command::new("kill").args(["-TERM", &format!("-{pid}")]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            self.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_keep_the_prompt_as_one_word() {
        let w = fill(AgentKind::Claude.default_template(), "uma flor \"bonita\" com 5 pétalas", "/opt/os", "/run/x.json", "");
        assert_eq!(w[0], "claude");
        assert_eq!(w[2], "uma flor \"bonita\" com 5 pétalas");
        assert!(w.contains(&"/run/x.json".to_string()));
        let c = fill(AgentKind::Codex.default_template(), "oi", "/opt/os", "", "");
        assert!(c.contains(&"mcp_servers.openstitch.command=/opt/os".to_string()));
        assert!(c.contains(&"mcp_servers.openstitch.args=[\"--mcp\"]".to_string()));
        assert_eq!(c.last().unwrap(), "oi");
        assert_eq!(split_words(r#"a "b c" 'd "e"' f\ g """#), vec!["a", "b c", "d \"e\"", "f g", ""]);
        // follow-ups carry the conversation id; typed text is never a placeholder
        let r = fill(AgentKind::Claude.default_continue(), "use {sessao}", "/opt/os", "/run/x.json", "abc-123");
        assert_eq!(r[2], "use {sessao}");
        assert_eq!(r[r.iter().position(|x| x == "--resume").unwrap() + 1], "abc-123");
        let k = fill(AgentKind::Codex.default_continue(), "ajuste", "/opt/os", "", "abc-123");
        assert_eq!(&k[k.len() - 2..], ["abc-123", "ajuste"]);
    }

    #[test]
    fn finds_the_conversation_id() {
        assert_eq!(session_of(r#"{"type":"system","subtype":"init","session_id":"916094cf-1c7d"}"#).as_deref(), Some("916094cf-1c7d"));
        assert_eq!(session_of("session id: 01a256b5-44e3-7c30").as_deref(), Some("01a256b5-44e3-7c30"));
        assert_eq!(session_of("outra linha"), None);
        let refused = readable(r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":"This command requires approval"}]}}"#);
        assert!(refused[0].contains("fora do OpenStitch"));
    }

    #[test]
    fn claude_events_become_short_lines() {
        let t = readable(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Vou desenhar."},{"type":"tool_use","name":"mcp__openstitch__adicionar_svg","input":{}}]}}"#);
        assert_eq!(t, vec!["Vou desenhar.", "▸ ferramenta: adicionar_svg"]);
        assert_eq!(readable("texto comum"), vec!["texto comum"]);
        assert!(readable(r#"{"type":"result","is_error":false,"total_cost_usd":0.1234}"#)[0].starts_with("■ pronto"));
    }

    #[test]
    fn runs_a_program_and_reads_its_output() {
        let words = vec!["sh".to_string(), "-c".to_string(), "echo ola; echo erro >&2".to_string()];
        let out: Arc<Mutex<Vec<String>>> = Default::default();
        let mut job = Job::start(&words, Path::new("/"), out.clone(), Default::default(), || {}).unwrap();
        let t0 = std::time::Instant::now();
        while job.finished().is_none() && t0.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        let l = out.lock().unwrap().clone();
        assert!(l.contains(&"ola".to_string()) && l.contains(&"erro".to_string()), "{l:?}");
        assert!(Job::start(&["programa-que-nao-existe-123".to_string()], Path::new("/"), Default::default(), Default::default(), || {}).is_err());
    }
}
