use super::*;

#[test]
fn a_path_value_appends_whole_lines_to_that_file() {
    let directory = std::env::temp_dir().join(format!("mount-trace-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("trace.jsonl");
    let _ = std::fs::remove_file(&file);
    // SAFETY: this is the only test in the crate that touches the variable.
    unsafe { std::env::set_var("FUJIMOD_MOUNT_TRACE", &file) };
    emit(|| serde_json::json!({"step": 1}));
    emit(|| serde_json::json!({"step": 2}));
    unsafe { std::env::remove_var("FUJIMOD_MOUNT_TRACE") };
    let mut built = false;
    emit(|| {
        built = true;
        serde_json::json!({"step": 3})
    });
    assert!(!built, "a report is built only while tracing is on");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "{\"step\":1}\n{\"step\":2}\n"
    );
    std::fs::remove_dir_all(&directory).unwrap();
}
