use fasm::language::load_program;
use fasm::{
    Design, FileId, Files, ImportPlace, Item, LoadError, LoadFault, load_design, load_design_from,
    parse_design,
};
use rstest::rstest;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{fs, io};
use tempfile::TempDir;

const V2: &str = "fasmpp 2\ndesign d for \"p\"\n";

/// The files of a test, each with its path and its text. The first is the main file.
struct Folder {
    root: TempDir,
    main: PathBuf,
}

impl Folder {
    fn new(files: &[(&str, &str)]) -> Self {
        let root = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let main = root.path().join(files[0].0);
        Self { root, main }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.root.path().join(path)
    }

    fn load(&self) -> Result<Design, LoadError> {
        load_design(&self.main)
    }

    /// The message of the fault, with paths from the root of the folder.
    fn fault(&self) -> String {
        let root = format!("{}/", self.root.path().display());
        self.load().unwrap_err().to_string().replace(&root, "")
    }
}

/// The text of `design` with the items of each file in the place of its `import`.
fn written_out(design: &Design) -> String {
    let items = design.all_items().cloned();
    let flat = Design {
        items: items
            .filter(|item| !matches!(item, Item::Import(_)))
            .collect(),
        ..design.clone()
    };
    flat.to_string()
}

fn v2(items: &str) -> String {
    format!("{V2}{items}")
}

#[rstest]
#[case::fasm("A.B = 1\n# c\n")]
#[case::version_1("fasmpp 1\ndesign \"d\" part \"p\"\n\nnet \"n\" gnd {\n}\n")]
#[case::version_2("fasmpp 2\ndesign d for \"p\"\n\nnet n {\n}\n")]
fn file_without_an_import_is_its_text(#[case] text: &str) {
    let folder = Folder::new(&[("top.fasmpp", text)]);
    let design = folder.load().unwrap();
    assert_eq!(design, parse_design(text).unwrap());
    assert_eq!(design.files, [folder.main]);
}

#[test]
fn import_holds_the_items_and_keeps_its_text() {
    let top = v2("\nA\n\nimport \"lib/b.fasmpp\" # c\n\nD\n\nimport \"e.fasmpp\"\n");
    let folder = Folder::new(&[
        ("top.fasmpp", &top),
        ("lib/b.fasmpp", &v2("B\nimport \"../lib/c.fasmpp\"\n")),
        ("lib/c.fasmpp", &v2("# own line\nC\n")),
        ("e.fasmpp", &v2("reserve X\n")),
    ]);
    let design = folder.load().unwrap();
    let expected = format!("{V2}\nA\nB\n# own line\nC\nD\n\nreserve X\n");
    assert_eq!(written_out(&design), expected);
    assert_eq!(design.to_string(), top);
}

const EVERY_NAME: &str = r#"
macro m<i> {
  inst i = S(X) {
    A.B
  }
  port a = i.A as n {
    outpin i.O
    inpin i.I
    pip T/A -> B
    i.O -> T/A ~> i.I -> p.b
    p[0].c ~> p[*].d
  }
  port w = T/W
  inst p = o(Y)
}

inst i = S(X)

net n {
  i.a ~> u[*].a
  u.a ~> [i.b, u[*].a]
}

inst u = m([X, Y])
inst v = m<2, up: 1>(u[0])

reserve X

A.B
"#;

const EVERY_NAME_WITH_A_PREFIX: &str = r#"
macro x/m<i> {
  inst i = S(X) {
    A.B
  }
  port a = i.A as n {
    outpin i.O
    inpin i.I
    pip T/A -> B
    i.O -> T/A ~> i.I -> p.b
    p[0].c ~> p[*].d
  }
  port w = T/W
  inst p = o(Y)
}

inst x/i = S(X)

net x/n {
  x/i.a ~> x/u[*].a
  x/u.a ~> [x/i.b, x/u[*].a]
}

inst x/u = m([X, Y])
inst x/v = m<2, up: 1>(u[0])

reserve X

A.B
"#;

#[rstest]
#[case::without_a_prefix("import \"lib.fasmpp\"", EVERY_NAME)]
#[case::with_a_prefix("import \"lib.fasmpp\" as x", EVERY_NAME_WITH_A_PREFIX)]
fn prefix_goes_before_every_name_at_the_top_level(#[case] import: &str, #[case] items: &str) {
    let folder = Folder::new(&[("top.fasmpp", &v2(import)), ("lib.fasmpp", &v2(EVERY_NAME))]);
    assert_eq!(written_out(&folder.load().unwrap()), v2(items));
}

#[test]
fn prefixes_of_nested_files_add_up() {
    let folder = Folder::new(&[
        (
            "top.fasmpp",
            &v2("import \"a.fasmpp\" as x\nimport \"b.fasmpp\"\n"),
        ),
        ("a.fasmpp", &v2("import \"b.fasmpp\" as y\ninst u = m(X)\n")),
        ("b.fasmpp", &v2("inst v = m(Y)\n")),
    ]);
    let expected = "\ninst x/y/v = m(Y)\ninst x/u = m(X)\n\
                    inst v = m(Y)\n";
    assert_eq!(written_out(&folder.load().unwrap()), v2(expected));
}

#[rstest]
#[case::without_a_prefix("import \"m.fasmpp\"\nimport \"./m.fasmpp\"\n", "\nA\n")]
#[case::through_another_file("import \"b.fasmpp\"\nimport \"m.fasmpp\"\n", "\nA\nB\n")]
#[case::with_the_same_prefix(
    "import \"p.fasmpp\" as x\nimport \"p.fasmpp\" as x\n",
    "\ninst x/u = m(X)\n"
)]
#[case::with_a_prefix_in_two_parts(
    "import \"q.fasmpp\" as x\nimport \"p.fasmpp\" as x/y\n",
    "\ninst x/y/u = m(X)\n"
)]
#[case::with_another_prefix(
    "import \"p.fasmpp\"\nimport \"p.fasmpp\" as x\n",
    "\ninst u = m(X)\ninst x/u = m(X)\n"
)]
fn file_adds_its_items_once_for_each_prefix(#[case] imports: &str, #[case] items: &str) {
    let folder = Folder::new(&[
        ("top.fasmpp", &v2(imports)),
        ("m.fasmpp", &v2("A\n")),
        ("b.fasmpp", &v2("import \"m.fasmpp\"\nB\n")),
        ("p.fasmpp", &v2("inst u = m(X)\n")),
        ("q.fasmpp", &v2("import \"p.fasmpp\" as y\n")),
    ]);
    assert_eq!(written_out(&folder.load().unwrap()), v2(items));
}

#[test]
fn design_keeps_the_place_of_each_statement_and_each_header() {
    let other = "fasmpp 2\ndesign lib for \"q\"\n\ninst u = m(X)\n";
    let folder = Folder::new(&[
        (
            "top.fasmpp",
            &v2("import \"a.fasmpp\"\ninst w = m(X)\n\
                 import \"./a.fasmpp\" as x\nimport \"b.fasmpp\"\n"),
        ),
        ("a.fasmpp", other),
        ("b.fasmpp", &v2("inst t = m(X)\n")),
    ]);
    let design = folder.load().unwrap();
    let paths = ["top.fasmpp", "a.fasmpp", "b.fasmpp"].map(|path| folder.path(path));
    assert_eq!(design.files, paths);
    let spans: Vec<_> = (design.all_items())
        .filter_map(|item| match item {
            Item::Instance(instance) => instance.span.as_ref(),
            _ => None,
        })
        .map(|span| (design.path(span.file).unwrap(), span.line))
        .collect();
    let [top, a, b] = &paths;
    assert_eq!(
        spans,
        [
            (a.as_path(), 4),
            (top.as_path(), 4),
            (a.as_path(), 4),
            (b.as_path(), 3)
        ]
    );
    let parts: Vec<_> = (design.items.iter())
        .filter_map(|item| match item {
            Item::Import(import) => import.imported.as_deref(),
            _ => None,
        })
        .map(|imported| (imported.header.part.as_str(), imported.file))
        .collect();
    assert_eq!(
        parts,
        [("q", FileId(1)), ("q", FileId(1)), ("p", FileId(2))]
    );
}

#[rstest]
#[case::missing(
    &[("import \"b.fasmpp\"\n")],
    "b.fasmpp: the file cannot be read: No such file or directory (os error 2). \
     a.fasmpp imports it on line 3"
)]
#[case::missing_in_an_imported_file(
    &["import \"b.fasmpp\"\n", "A\n\nimport \"lib/c.fasmpp\"\n"],
    "lib/c.fasmpp: the file cannot be read: No such file or directory (os error 2). \
     b.fasmpp imports it on line 5"
)]
#[case::syntax_error(
    &["\nimport \"b.fasmpp\"\n", "inst u\n"],
    "b.fasmpp: unexpected end of line at line 3, column 7, expected =. \
     a.fasmpp imports it on line 4"
)]
#[case::invalid_value(
    &["import \"b.fasmpp\"\n", "A = 2\n"],
    "b.fasmpp: line 3: value 2 does not fit in width 1 for feature A. \
     a.fasmpp imports it on line 3"
)]
#[case::file_that_imports_itself(
    &["import \"a.fasmpp\"\n"],
    "a.fasmpp: the file imports itself, as a.fasmpp -> a.fasmpp. Remove one of these `import` \
     lines. a.fasmpp imports it on line 3"
)]
#[case::cycle(
    &["import \"b.fasmpp\"\n", "import \"c.fasmpp\" as x\n", "A\nimport \"a.fasmpp\"\n"],
    "a.fasmpp: the file imports itself, as a.fasmpp -> b.fasmpp -> c.fasmpp -> a.fasmpp. Remove \
     one of these `import` lines. c.fasmpp imports it on line 4"
)]
#[case::cycle_that_starts_later(
    &["import \"b.fasmpp\"\n", "import \"c.fasmpp\"\n", "import \"b.fasmpp\"\n"],
    "b.fasmpp: the file imports itself, as b.fasmpp -> c.fasmpp -> b.fasmpp. Remove one of \
     these `import` lines. c.fasmpp imports it on line 3"
)]
fn faulty_import_names_the_files(#[case] items: &[&str], #[case] fault: &str) {
    let names = ["a.fasmpp", "b.fasmpp", "c.fasmpp"];
    let texts: Vec<_> = items.iter().map(|items| v2(items)).collect();
    let files: Vec<_> = (names.into_iter())
        .zip(texts.iter().map(String::as_str))
        .collect();
    assert_eq!(Folder::new(&files).fault(), fault);
}

#[rstest]
#[case::version_1("fasmpp 1\ndesign \"d\" part \"p\"\n")]
#[case::no_header("A\n")]
fn imported_file_of_version_1_is_a_fault(#[case] text: &str) {
    let main = v2("import \"b.fasmpp\"\n");
    let folder = Folder::new(&[("a.fasmpp", &main), ("b.fasmpp", text)]);
    assert_eq!(
        folder.fault(),
        "b.fasmpp: an imported file needs version 2, but this one has version 1. Give it a \
         header with that version. a.fasmpp imports it on line 3"
    );
}

#[test]
fn cycle_through_folders_is_a_fault() {
    let folder = Folder::new(&[
        ("top/a.fasmpp", &v2("import \"../lib/b.fasmpp\"\n")),
        ("lib/b.fasmpp", &v2("import \"../top/a.fasmpp\"\n")),
    ]);
    let error = folder.load().unwrap_err();
    let place = ImportPlace {
        file: folder.path("top/../lib/b.fasmpp"),
        line: 3,
        bytes: 26..50,
    };
    assert_eq!(error.imported_by.as_deref(), Some(&place));
    let LoadFault::Cycle(files) = error.fault else {
        panic!("{error}")
    };
    let paths = [
        "top/a.fasmpp",
        "top/../lib/b.fasmpp",
        "top/../lib/../top/a.fasmpp",
    ];
    assert_eq!(files, paths.map(|path| folder.path(path)));
}

#[rstest]
#[case::missing("b.fasmpp", b"")]
#[case::not_text("a.fasmpp", b"# \xff\n")]
fn main_file_that_cannot_be_read_is_a_fault(#[case] name: &str, #[case] bytes: &[u8]) {
    let folder = Folder::new(&[("a.fasmpp", "")]);
    fs::write(folder.path("a.fasmpp"), bytes).unwrap();
    let error = load_design(&folder.path(name)).unwrap_err();
    assert_eq!(error.file, folder.path(name));
    assert_eq!(error.imported_by, None);
    assert!(matches!(error.fault, LoadFault::Read(_)), "{error}");
}

#[rstest]
#[case::windows("\r\n")]
#[case::old_mac("\r")]
fn every_line_end_is_read(#[case] end: &str) {
    let text = v2("inst i = S(X) {\n  A # c\n}\n");
    let folder = Folder::new(&[("a.fasmpp", &text.replace('\n', end))]);
    assert_eq!(folder.load().unwrap(), parse_design(&text).unwrap());
    let broken = v2("inst i\n");
    let folder = Folder::new(&[("a.fasmpp", &broken.replace('\n', end))]);
    let fault = format!("a.fasmpp: {}", parse_design(&broken).unwrap_err());
    assert_eq!(folder.fault(), fault);
}

/// The disk, with the text that an editor has for some files.
struct Open(HashMap<PathBuf, &'static str>);

impl Files for Open {
    fn identity(&mut self, path: &Path) -> io::Result<PathBuf> {
        let folder = path.parent().unwrap().canonicalize()?;
        Ok(folder.join(path.file_name().unwrap()))
    }

    fn text(&mut self, path: &Path) -> io::Result<impl AsRef<str>> {
        let identity = self.identity(path)?;
        let open = self.0.get(&identity).map(|text| v2(text));
        open.map_or_else(|| fs::read_to_string(path), Ok)
    }
}

#[rstest]
#[case::main_file("lib/top.fasmpp", "MAIN\n", "\nMAIN\n")]
#[case::imported_file("lib/b.fasmpp", "OPEN\n", "\nTOP\nOPEN\n")]
#[case::import_that_only_the_open_text_has("lib/b.fasmpp", "import \"c.fasmpp\"\n", "\nTOP\nC\n")]
fn open_text_wins_over_the_disk(
    #[case] open: &str,
    #[case] text: &'static str,
    #[case] items: &str,
) {
    let folder = Folder::new(&[
        ("lib/top.fasmpp", &v2("TOP\nimport \"../lib/b.fasmpp\"\n")),
        ("lib/b.fasmpp", &v2("DISK\n")),
        ("lib/c.fasmpp", &v2("C\n")),
    ]);
    let root = folder.root.path().canonicalize().unwrap();
    let source = Open(HashMap::from([(root.join(open), text)]));
    let design = load_design_from(&folder.main, source).unwrap();
    assert_eq!(written_out(&design), v2(items));
}

#[test]
fn file_that_is_only_open_is_imported() {
    let folder = Folder::new(&[("top.fasmpp", &v2("import \"new.fasmpp\"\n"))]);
    let root = folder.root.path().canonicalize().unwrap();
    let source = Open(HashMap::from([(root.join("new.fasmpp"), "NEW\n")]));
    let design = load_design_from(&folder.main, source).unwrap();
    assert_eq!(written_out(&design), v2("\nNEW\n"));
}

#[test]
fn program_has_each_file_once() {
    let folder = Folder::new(&[
        (
            "top.fasmpp",
            &v2("import \"b.fasmpp\" as b\nimport \"lib/c.fasmpp\"\nx = 1\n"),
        ),
        ("b.fasmpp", &v2("import \"lib/../lib/c.fasmpp\"\n")),
        ("lib/c.fasmpp", &v2("y = 2\n")),
    ]);
    let program = load_program(&folder.main).unwrap();
    let imports: Vec<_> = program
        .files()
        .iter()
        .map(|file| file.imports.clone())
        .collect();
    assert_eq!(
        imports,
        [
            vec![Some(FileId(1)), Some(FileId(2))],
            vec![Some(FileId(2))],
            vec![]
        ]
    );
    assert_eq!(program.main().statements.len(), 1);
}

#[rstest]
#[case::missing(
    &["import \"b.fasmpp\"\n"],
    "b.fasmpp: the file cannot be read: No such file or directory (os error 2). \
     a.fasmpp imports it on line 3"
)]
#[case::syntax_error(
    &["import \"b.fasmpp\"\n", "x = \n"],
    "b.fasmpp: unexpected end of line at line 3, column 5, expected a name, a value, `[` or `(`. \
     a.fasmpp imports it on line 3"
)]
#[case::cycle(
    &["import \"b.fasmpp\"\n", "import \"a.fasmpp\" as a\n"],
    "a.fasmpp: the file imports itself, as a.fasmpp -> b.fasmpp -> a.fasmpp. Remove one of \
     these `import` lines. b.fasmpp imports it on line 3"
)]
fn faulty_import_of_a_program_names_the_files(#[case] items: &[&str], #[case] fault: &str) {
    let texts: Vec<_> = items.iter().map(|items| v2(items)).collect();
    let names = ["a.fasmpp", "b.fasmpp"].into_iter();
    let files: Vec<_> = names.zip(texts.iter().map(String::as_str)).collect();
    let folder = Folder::new(&files);
    let root = format!("{}/", folder.root.path().display());
    let error = load_program(&folder.main).unwrap_err().to_string();
    assert_eq!(error.replace(&root, ""), fault);
}
