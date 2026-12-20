use std::fs;
use std::path::{Path, PathBuf};

use paint_list_api::PaintEnvelope;
use paint_list_render::translate_paint_list;

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("corpus")
}

fn blessing() -> bool {
    std::env::var("NETRENDER_CORPUS_BLESS").is_ok()
}

fn fixtures() -> Vec<PathBuf> {
    let dir = corpus_dir();
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read corpus dir {}: {e}", dir.display()))
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("paintlist"))
        .collect();
    paths.sort();
    paths
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .expect("fixture stem")
        .to_string()
}

fn load(path: &Path) -> (Vec<u8>, PaintEnvelope) {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let envelope: PaintEnvelope = postcard::from_bytes(&bytes).unwrap_or_else(|e| {
        panic!(
            "{} is not a postcard-encoded PaintEnvelope: {e}\n\
             If the vocabulary changed shape, the fixture must be re-captured, \
             not hand-edited.",
            path.display()
        )
    });
    (bytes, envelope)
}

#[test]
fn corpus_is_populated() {
    let found = fixtures();
    assert!(
        !found.is_empty(),
        "no *.paintlist fixtures in {}. Regenerate the seeds with \
         `cargo run -p paint_list_render --example seed_corpus`.",
        corpus_dir().display()
    );
}

#[test]
fn every_fixture_has_provenance() {
    for path in fixtures() {
        let sidecar = path.with_extension("provenance");
        let text = fs::read_to_string(&sidecar).unwrap_or_else(|e| {
            panic!(
                "{} has no readable .provenance sidecar ({e}).\n\
                 See tests/corpus/README.md for the required keys.",
                path.display()
            )
        });
        for key in ["source:", "captured:", "describes:"] {
            assert!(
                text.lines().any(|l| l.trim_start().starts_with(key)),
                "{} is missing a `{key}` line",
                sidecar.display()
            );
        }
    }
}

#[test]
fn wire_encoding_round_trips() {
    for path in fixtures() {
        let (bytes, envelope) = load(&path);
        let reencoded = postcard::to_allocvec(&envelope)
            .unwrap_or_else(|e| panic!("re-encode {}: {e}", path.display()));
        assert_eq!(
            reencoded,
            bytes,
            "{} does not round-trip through postcard ({} bytes in, {} out). \
             The PaintEnvelope wire representation changed.",
            path.display(),
            bytes.len(),
            reencoded.len()
        );
    }
}

#[test]
fn translation_matches_recorded_ops() {
    let mut blessed = Vec::new();
    let mut failures = Vec::new();

    for path in fixtures() {
        let (_, envelope) = load(&path);
        let actual = match translate_paint_list(&envelope) {
            Ok(scene) => scene.dump_ops(),
            Err(error) => format!("Translation refused: {error}\n"),
        };

        let golden_path = path.with_extension("ops");

        if blessing() {
            fs::write(&golden_path, &actual)
                .unwrap_or_else(|e| panic!("write {}: {e}", golden_path.display()));
            blessed.push(stem(&path));
            continue;
        }

        record_difference(
            &mut failures,
            &stem(&path),
            fs::read_to_string(&golden_path),
            &actual,
        );
    }

    assert!(
        failures.is_empty(),
        "{} corpus fixture(s) failed:\n\n{}\n\nIf intended, re-record with NETRENDER_CORPUS_BLESS=1 and review every change.",
        failures.len(),
        failures.join("\n\n"),
    );

    if !blessed.is_empty() {
        panic!(
            "recorded {} golden(s): {}. \
             Re-run without NETRENDER_CORPUS_BLESS to verify.",
            blessed.len(),
            blessed.join(", ")
        );
    }
}

fn record_difference(
    failures: &mut Vec<String>,
    name: &str,
    expected: std::io::Result<String>,
    actual: &str,
) {
    let expected = match expected {
        Ok(expected) => expected.replace("\r\n", "\n"),
        Err(error) => {
            failures.push(format!("{name}: cannot read recorded .ops: {error}"));
            return;
        }
    };
    if actual != expected {
        let (line, expected_line, actual_line) = first_difference(&expected, actual);
        failures.push(format!(
            "{name} translated differently than recorded.\nFirst difference at line {line}:\n  expected: {expected_line}\n  actual:   {actual_line}\n({} expected lines, {} actual)",
            expected.lines().count(), actual.lines().count(),
        ));
    }
}

#[test]
fn reports_later_mismatches_and_missing_goldens_after_first_failure() {
    let mut failures = Vec::new();
    record_difference(&mut failures, "first", Ok("old\n".into()), "new\n");
    record_difference(&mut failures, "matching", Ok("same\r\n".into()), "same\n");
    record_difference(
        &mut failures,
        "later",
        Ok("one\ntwo\n".into()),
        "one\nchanged\n",
    );
    record_difference(
        &mut failures,
        "missing",
        Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
        "ops\n",
    );
    assert_eq!(failures.len(), 3);
    assert!(failures[0].contains("first translated differently"));
    assert!(failures[1].contains("later translated differently"));
    assert!(failures[1].contains("line 2"));
    assert!(failures[2].contains("missing: cannot read recorded .ops"));
}

fn first_difference(expected: &str, actual: &str) -> (usize, String, String) {
    let mut exp = expected.lines();
    let mut act = actual.lines();
    let mut line_no = 0;
    loop {
        line_no += 1;
        match (exp.next(), act.next()) {
            (None, None) => return (line_no, "<none>".into(), "<none>".into()),
            (e, a) if e != a => {
                return (
                    line_no,
                    e.unwrap_or("<none>").to_string(),
                    a.unwrap_or("<none>").to_string(),
                )
            }
            _ => {}
        }
    }
}
