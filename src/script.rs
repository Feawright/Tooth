//! Runs a `.thx` script. It's compiled into a temporary folder, which is deleted afterwards.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::lexer::Lexer;
use crate::parser::{emit_extensions, emit_module, Module, ParseError, Parser, Project, Stmt};
use crate::project::{infix_header, located};
use crate::token::{Token, TokenKind};

const EXTENSION: &str = "thx";
/// What the parser calls the script's one module.
const MODULE: &str = "__main__";

/// A generated file: its name and its Python source.
type Output = (&'static str, String);

/// Compile the script at `path` and run it. Returns the script's exit code.
pub fn run(path: &Path, args: &[OsString]) -> Result<i32, String> {
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION)) {
        return Err(format!("{}: not a .{EXTENSION} script", path.display()));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // Some Windows editors start the file with a byte order mark.
    let files = compile(path, text.trim_start_matches('\u{feff}'))?;

    let dir = temp_dir()?;
    let result = execute(&dir, &files, args);
    let _ = fs::remove_dir_all(&dir);
    result
}

fn compile(path: &Path, text: &str) -> Result<Vec<Output>, String> {
    let tokens = Lexer::new(text).tokenise();
    let declared = declared(text, &tokens).map_err(|e| located(path, text, e))?;

    let mut project = Project::default();
    project.modules.entry(MODULE.to_string()).or_default();
    project.module = MODULE.to_string();
    project.extensions.insert(MODULE.to_string(), declared.methods.clone());
    project.properties.insert(MODULE.to_string(), declared.properties.clone());
    project.operators.insert(MODULE.to_string(), declared.operators);

    let mut parser = Parser::new(text, tokens);
    parser.project = project;
    parser.predeclare();
    let body = parser.script().map_err(|e| located(path, text, e))?;

    // Two definitions for one type would silently replace each other.
    let mut extended = HashSet::new();
    for stmt in &body {
        // `get` and `set` share a name; `fn` and `let` take both halves.
        let (target, name, halves): (_, _, &[&str]) = match stmt {
            Stmt::Extension { target, method, .. } => (target, method, &["read", "write"]),
            Stmt::Property { target, name, kind, .. } => match *kind {
                "get" => (target, name, &["read"]),
                "set" => (target, name, &["write"]),
                _ => (target, name, &["read", "write"]),
            },
            _ => continue,
        };
        for half in halves {
            if !extended.insert(format!("{half} {target:?}.{name}")) {
                let path = path.display();
                return Err(format!("{path}: `{name}` is defined twice for the same type"));
            }
        }
    }

    let extensions = parser.extensions.iter().cloned().collect();
    let properties = parser.properties.iter().cloned().collect();
    let code = emit_module(&Module { name: None, body, extensions, properties });
    let mut files = vec![("__main__.py", code)];
    if !declared.methods.is_empty() {
        let names: BTreeSet<&str> = declared.methods.iter().map(String::as_str).collect();
        let properties = declared.properties.iter().map(String::as_str).collect();
        files.push(("__extensions.py", emit_extensions(&names, &properties)));
    }
    Ok(files)
}

/// What a script adds to types. The parser needs to know before it gets there.
#[derive(Default)]
struct Declared {
    /// Extension names: methods and properties.
    methods: HashSet<String>,
    properties: HashSet<String>,
    /// Infix methods and their levels.
    operators: HashMap<String, u8>,
}

fn declared(text: &str, tokens: &[Token]) -> Result<Declared, ParseError> {
    let word = |i: usize| tokens.get(i).map_or("", |t| t.text(text));
    let mut found = Declared::default();
    let (mut depth, mut line_start, mut in_class) = (0, true, false);
    for (i, token) in tokens.iter().enumerate() {
        match token.kind {
            TokenKind::Indent => depth += 1,
            TokenKind::Dedent => depth -= 1,
            TokenKind::Newline | TokenKind::Eof => {}
            _ if line_start => {
                let over = depth == 0 && word(i) == "override" && word(i + 3) == ".";
                let i = if over { i + 1 } else { i };
                let first = word(i);
                if depth == 0 {
                    in_class = matches!(first, "class" | "instance");
                }
                let mut operator = None;
                if depth == 0 && matches!(first, "fn" | "get" | "set" | "let") && word(i + 2) == "." {
                    let name = word(i + 3).to_string();
                    if first != "fn" {
                        found.properties.insert(name.clone());
                    }
                    found.methods.insert(name);
                } else if first == "infix" {
                    let (bp, at) = infix_header(word, i);
                    if depth == 0 && word(at + 1) == "." {
                        found.methods.insert(word(at + 2).to_string());
                        operator = Some((word(at + 2), bp));
                    } else if depth == 1 && in_class {
                        operator = Some((word(at), bp));
                    }
                }
                if let Some((name, bp)) = operator {
                    if found.operators.insert(name.to_string(), bp).is_some_and(|old| old != bp) {
                        let message = format!("infix method `{name}` has two different levels");
                        return Err(ParseError { span: token.span, message });
                    }
                }
            }
            _ => {}
        }
        line_start = matches!(token.kind, TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent);
    }
    Ok(found)
}

/// A new, empty folder under the system's temporary folder.
fn temp_dir() -> Result<PathBuf, String> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("tooth-{}-{stamp}", std::process::id()));
    fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Python runs in the current folder, so relative paths in the script work as expected.
fn execute(dir: &Path, files: &[Output], args: &[OsString]) -> Result<i32, String> {
    for (name, code) in files {
        let path = dir.join(name);
        fs::write(&path, code).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let status = Command::new("python")
        .arg(dir)
        .args(args)
        .status()
        .map_err(|e| format!("couldn't start Python: {e}"))?;
    Ok(status.code().unwrap_or(1))
}