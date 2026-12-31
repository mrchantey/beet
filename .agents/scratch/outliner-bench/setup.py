"""Writes the three parser benches, one cargo workspace beside this file."""

from pathlib import Path

ROOT = Path(__file__).parent

DEPENDENCIES = {
    "tree_sitter": 'tree-sitter = "0.26"\ntree-sitter-rust = "0.24"',
    "ra_syntax": 'ra_ap_syntax = "*"',
    "syn": 'syn = { version = "2", features = ["full", "extra-traits"] }\n'
    'proc-macro2 = { version = "1", features = ["span-locations"] }',
}

SHARED = """
use std::path::{Path, PathBuf};
use std::time::Instant;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !path.ends_with("target") {
                walk(&path, out)
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path)
        }
    }
}

fn main() {
    let mut files = vec![];
    walk(Path::new(&std::env::args().nth(1).unwrap()), &mut files);
    let texts: Vec<String> = files
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .collect();
    let bytes: usize = texts.iter().map(String::len).sum();
    let start = Instant::now();
    let (mut failed, mut comments) = (0usize, 0usize);
    for text in &texts {
        let (bad, count) = parse(text);
        failed += bad as usize;
        comments += count;
    }
    println!(
        "files {} bytes {} ms {} failed {} comments {}",
        texts.len(), bytes, start.elapsed().as_millis(), failed, comments
    );
}
"""

PARSE = {
    "tree_sitter": """
fn parse(text: &str) -> (bool, usize) {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&tree_sitter_rust::LANGUAGE.into()).unwrap();
    let tree = parser.parse(text, None).unwrap();
    let mut count = 0;
    let mut stack = vec![tree.root_node()];
    while let Some(node) = stack.pop() {
        count += node.kind().ends_with("_comment") as usize;
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
    }
    (tree.root_node().has_error(), count)
}
""",
    "ra_syntax": """
use ra_ap_syntax::{Edition, SourceFile, SyntaxKind};
fn parse(text: &str) -> (bool, usize) {
    let parsed = SourceFile::parse(text, Edition::Edition2024);
    let count = parsed
        .syntax_node()
        .descendants_with_tokens()
        .filter(|part| part.kind() == SyntaxKind::COMMENT)
        .count();
    (!parsed.errors().is_empty(), count)
}
""",
    "syn": """
fn parse(text: &str) -> (bool, usize) {
    // syn's tree has no node for a plain comment, so there is nothing to count
    match syn::parse_file(text) {
        Ok(file) => {
            std::hint::black_box(&file);
            (false, 0)
        }
        Err(_) => (true, 0),
    }
}
""",
}

members = ", ".join(f'"{name}"' for name in DEPENDENCIES)
(ROOT / "Cargo.toml").write_text(f'[workspace]\nmembers = [{members}]\nresolver = "2"\n')
for name, dependencies in DEPENDENCIES.items():
    source = ROOT / name / "src"
    source.mkdir(parents=True, exist_ok=True)
    (ROOT / name / "Cargo.toml").write_text(
        f'[package]\nname = "bench_{name}"\nversion = "0.0.0"\nedition = "2024"\n\n[dependencies]\n{dependencies}\n'
    )
    (source / "main.rs").write_text(SHARED + PARSE[name])
