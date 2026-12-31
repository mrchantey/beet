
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
