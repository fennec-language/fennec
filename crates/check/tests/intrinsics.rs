//! `@intrinsic` functions: std's machine operations, written as a signature with no body,
//! which the compiler provides. A program's own code can't write or import one.

use crate::{helps, problems, problems_as_written};

#[test]
fn only_the_standard_library_has_intrinsics() {
    assert_eq!(
        problems_as_written("@intrinsic\ndef int_add(a: int, b: int) -> int\n"),
        ["only the standard library has `@intrinsic` functions @ @intrinsic"]
    );
    assert_eq!(
        problems("from std.intrinsics import int_add\n\ndef main(stdout: Stdout):\n    pass\n"),
        ["`std.intrinsics` is for the standard library @ from std.intrinsics import int_add"]
    );
}

/// `stop` is a likely name to try, and the one std has is for its own code.
#[test]
fn a_name_only_intrinsics_has_is_never_said_to_be_imported() {
    assert_eq!(
        helps("def main(stdout: Stdout):\n    stop(\"no fuel\")\n"),
        ["fail with an error the caller handles, as `fail Failed(why=\"...\")`"]
    );
    assert_eq!(
        helps("def main(stdout: Stdout):\n    stdout.print(type_name(3))\n"),
        [
            "give it a value first, as `type_name = ...`, or check the spelling: the `type_name` in `std.intrinsics` is for its own code only"
        ]
    );
}

/// A program can't say where a failure was raised: `intrinsics.raised` is only written in by
/// lowering, for a `fail` in a block held for a `with` source's cleanup (#2720). Imported, it's
/// refused as every intrinsic is, and it's no name of the program's besides. Named in a program,
/// `intrinsics` is a value that doesn't exist, since only lowering writes a name with a dot in it.
#[test]
fn a_program_cant_say_where_a_failure_was_raised() {
    let imported = "from std.intrinsics import raised\n\nerror Oops:\n    code: int\n\n\
                    def main(stdout: Stdout) fails Oops:\n    fail raised(Oops(code=1), start=0, end=5)\n";
    assert_eq!(
        problems(imported),
        [
            "`std.intrinsics` is for the standard library @ from std.intrinsics import raised",
            "`raised` doesn't exist @ raised"
        ]
    );
    let named = "error Oops:\n    code: int\n\n\
                 def main(stdout: Stdout) fails Oops:\n    fail intrinsics.raised(Oops(code=1), start=0, end=5)\n";
    assert_eq!(problems(named), ["`intrinsics` doesn't exist @ intrinsics"]);
}

/// A method an `extend` adds has its annotations, as a type's own methods do: a program's can be
/// `@hot`, and only std's can be `@intrinsic`.
#[test]
fn an_extensions_method_has_its_annotations_checked() {
    let program = "struct Point:\n    x = 0\n\nextend Point:\n    @hot\n    def moved(self) -> int:\n        return self.x + 1\n";
    assert_eq!(problems_as_written(program), Vec::<String>::new());
    assert_eq!(
        problems_as_written(&program.replace("@hot", "@intrinsic")),
        ["only the standard library has `@intrinsic` functions @ @intrinsic"]
    );
}

#[test]
fn a_def_without_a_body_needs_one() {
    assert_eq!(
        problems_as_written(
            "def double(n: int) -> int\n\ndef main(stdout: Stdout):\n    stdout.print(double(2))\n"
        ),
        ["`double` has no body @ def double(n: int) -> int"]
    );
    assert_eq!(
        problems_as_written("def double(n: int) -> int\n    n * 2\n"),
        ["parse: expected `:`, found the end of the line"]
    );
}

#[test]
fn a_def_takes_no_other_annotation() {
    assert_eq!(
        problems_as_written(
            "struct Point:\n    x = 0\n\n    @inline\n    def moved(self) -> int:\n        return self.x + 1\n"
        ),
        ["`@inline` isn't something a `def` can have @ @inline"]
    );
    assert_eq!(
        problems_as_written("@skip\nlimit = 3\n"),
        ["parse: an annotation goes above a field or a `def`"]
    );
}
