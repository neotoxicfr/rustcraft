"""Tests of `check_pure_move.py` (`python -I tools/test_check_pure_move.py`): the script runs on a
throwaway git repository (the old file staged, its tree as the base revision, no commit) and must
refuse every change it used to let through."""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "check_pure_move.py"
SCRATCH = HERE.parent / "target" / "tools-tests"


def check(old, new_files, *flags):
    """(exit status, output) of the script for `old` moved into `new_files`."""
    SCRATCH.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=SCRATCH) as t:

        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}  # never the outer repository

        def git(*args):
            return subprocess.run(["git", *args], cwd=t, env=env, capture_output=True, text=True, check=True).stdout

        git("init", "-q")
        Path(t, "old.rs").write_text(old, encoding="utf-8", newline="\n")
        git("add", "old.rs")
        tree = git("write-tree").strip()
        paths = []
        for k, text in enumerate(new_files):
            p = Path(t, f"new{k}.rs")
            p.write_text(text, encoding="utf-8", newline="\n")
            paths.append(str(p))
        r = subprocess.run(
            [sys.executable, "-I", "-X", "utf8", str(SCRIPT), tree, "old.rs", *paths, *flags],
            cwd=t, env=env, capture_output=True, text=True, encoding="utf-8", timeout=120,
        )
        return r.returncode, r.stdout + r.stderr


class PureMove(unittest.TestCase):
    def assertPasses(self, old, new_files, *flags):
        code, out = check(old, new_files, *flags)
        self.assertEqual(code, 0, out)
        return out

    def assertRefuses(self, old, new_files, *flags, says=None):
        code, out = check(old, new_files, *flags)
        self.assertEqual(code, 1, out)
        self.assertNotIn("Traceback", out)
        if says:
            self.assertIn(says, out)
        return out

    def test_plain_move_with_crate_visibility_and_docs(self):
        old = "/// Doc.\nfn f() -> u8 {\n    1\n}\n\nstruct S;\n"
        out = self.assertPasses(old, ["pub(crate) fn f() -> u8 {\n    1\n}\n", "/// Other doc.\nstruct S;\n"])
        self.assertIn("2 items moved unchanged", out)

    def test_plain_pub_is_compared(self):
        # Widening to `pub` can expose the item outside a library crate: not a pure move.
        self.assertRefuses("fn f() {}\n", ["pub fn f() {}\n"], says="FAIL <root>::f")

    def test_changed_macro_rules_is_refused(self):
        old = "macro_rules! m {\n    () => {\n        1\n    };\n}\n"
        self.assertRefuses(old, [old.replace("1", "2")], says="FAIL <root>::m")
        self.assertPasses(old, [old])

    def test_line_not_understood_is_refused(self):
        # A body indented by two spaces is not read item by item: reported, never passed over.
        old = "impl S {\n  fn f() -> u8 { 1 }\n}\n"
        self.assertRefuses(old, [old.replace("1", "2")], says="NOT UNDERSTOOD")

    def test_doc_comment_lookalike_inside_a_raw_string_is_compared(self):
        old = 'const S: &str = r"\n/// alpha\n";\n\nfn g() {\n}\n'
        self.assertRefuses(old, [old.replace("alpha", "beta")], says="FAIL <root>::S")
        self.assertPasses(old, ["/// Doc.\n" + old])

    def test_closing_brace_followed_by_a_comment(self):
        old = "fn f() {\n    g();\n} // end of f\n"
        out = self.assertPasses(old, [old])
        self.assertIn("1 items moved unchanged", out)

    def test_attribute_removed_from_an_impl_block_is_refused(self):
        old = "#[cfg(unix)]\nimpl S {\n    fn f() {}\n}\n"
        self.assertRefuses(old, ["impl S {\n    fn f() {}\n}\n"], says="FAIL #[cfg(unix)] impl S::f")
        self.assertPasses(old, [old])

    def test_two_renames_need_two_copies(self):
        old = "fn f() {}\nfn g() {}\n"
        self.assertRefuses(old, ["fn h() {}\n"], "--rename", "f=h", "--rename", "g=h", says="expected 2 copy(ies), found 1")
        self.assertPasses(old, ["fn h() {}\n", "fn h() {}\n"], "--rename", "f=h", "--rename", "g=h")

    def test_rename_of_a_generic_function_and_of_a_struct(self):
        old = "fn f<T>(x: T) -> T {\n    x\n}\n\nstruct A(u8);\n"
        new = "fn g<T>(x: T) -> T {\n    x\n}\n\nstruct B(u8);\n"
        self.assertPasses(old, [new], "--rename", "f=g", "--rename", "A=B")

    def test_shader_code_in_a_raw_string_is_not_an_item(self):
        old = 'const WGSL: &str = r#"\nfn vs() {\n}\n"#;\n'
        out = self.assertPasses(old, [old])
        self.assertIn("1 items moved unchanged", out)


if __name__ == "__main__":
    unittest.main()
