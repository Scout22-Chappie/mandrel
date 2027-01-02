use std::{path::Path, process::Command};
pub fn compare(original: impl AsRef<Path>, delivery: impl AsRef<Path>) {
    let result = Command::new("python")
        .args(["-B", "acceptance/golden_integer.py"])
        .arg(original.as_ref())
        .arg(delivery.as_ref())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        String::from_utf8(result.stdout).unwrap().trim(),
        "all historical streams and metadata checked"
    );
}
