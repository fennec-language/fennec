// A test file for `test-oracle-programs.sh`, whose programs `test-programs.py` takes out of it.
// "def main(stdout: Stdout):\n" in a comment is no program.
#[test]
fn one_that_agrees() {
    run("def main(stdout: Stdout):\n    stdout.print(\"one\")\n");
}

#[test]
fn two_that_differ() {
    run("def main(stdout: Stdout):\n    stdout.print(\"two\")\n");
    run(r#"def main(stdout: Stdout):
    stdout.print("three")
"#);
}

#[test]
fn a_template() {
    run(&format!("def main(stdout: Stdout):\n    stdout.print({{}})\n", 1));
}
