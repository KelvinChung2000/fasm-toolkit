use fasm::parse;
use fasmpp::language::{LoadedProgram, parse_program};
use fasmpp::{
    FileId, Files, ImportPlace, Item, LoadError, LoadFault, Source, format, is_program,
    load_source, load_source_from,
};
use rstest::rstest;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{fs, io};
#[cfg(unix)]
use std::{io::Write, os::fd::AsRawFd};
use tempfile::TempDir;

const HEADER: &str = "design d for \"p\"\n";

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

    fn load(&self) -> Result<Source, LoadError> {
        load_source(&self.main)
    }

    fn program(&self) -> LoadedProgram {
        program_of(self.load().unwrap())
    }

    /// The message of the fault, with paths from the root of the folder.
    fn fault(&self) -> String {
        let root = format!("{}/", self.root.path().display());
        self.load().unwrap_err().to_string().replace(&root, "")
    }
}

fn program_of(source: Source) -> LoadedProgram {
    match source {
        Source::Program(program) => program,
        design => panic!("{design:?} is not a program"),
    }
}

fn program(statements: &str) -> String {
    format!("{HEADER}{statements}")
}

/// The text of each file of `program`, without its header.
fn texts(program: &LoadedProgram) -> Vec<String> {
    let files = program.files().iter();
    files
        .map(|file| file.program.to_string()[HEADER.len()..].trim().to_owned())
        .collect()
}

#[rstest]
#[case::empty("", &[])]
#[case::blank_lines("\n\n \t\nA\n\n", &[(4, "A")])]
#[case::spaces_and_comments(
    "\tA.B[3:0] = 4'b1 { a = \"é\" } # c \n  # d\nC",
    &[(1, "A.B[3:0] = 4'b1 { a = \"é\" } # c"), (2, "# d"), (3, "C")]
)]
fn fasm_is_a_design_of_lines_with_their_places(
    #[case] text: &str,
    #[case] expected: &[(u32, &str)],
) {
    let folder = Folder::new(&[("top.fasm", text)]);
    let Source::Fasm(design) = folder.load().unwrap() else {
        panic!("{text} is a program");
    };
    assert_eq!(design.header, None);
    let statements = design.items.iter().map(|item| match item {
        Item::Line(statement) => statement,
        other => panic!("{other:?}"),
    });
    let (lines, places): (Vec<_>, Vec<_>) = statements
        .map(|statement| {
            let span = statement.span.as_ref().unwrap();
            let bytes = span.bytes.as_ref().unwrap();
            let written = &text[bytes.start as usize..bytes.end as usize];
            (statement.line.clone(), (span.line, written))
        })
        .unzip();
    assert_eq!(lines, parse(text).unwrap());
    assert_eq!(places, expected);
}

#[rstest]
#[case::name("design d", true)]
#[case::spaces(" \tdesign \t_d", true)]
#[case::name_in_backticks("design `1`", true)]
#[case::reserved_word("design for", true)]
#[case::comments_and_blank_lines("# c\n\n \t\n  #\ndesign d", true)]
#[case::empty("", false)]
#[case::feature("design", false)]
#[case::value("design = 1", false)]
#[case::annotation("design { a = \"b\" }", false)]
#[case::comment("design # d", false)]
#[case::name_with_a_dot("design.d", false)]
#[case::longer_word("designs d", false)]
#[case::name_on_the_next_line("design\nd", false)]
#[case::below_a_line("A\ndesign d", false)]
fn the_first_line_with_content_starts_a_program(#[case] text: &str, #[case] expected: bool) {
    assert_eq!(is_program(text), expected);
}

#[rstest]
#[case::fasm("A  =  1", "A = 1\n")]
#[case::fasm_without_a_line("\n", "")]
#[case::program("design  d for\"p\"\nx=1", "design d for \"p\"\n\nx = 1\n")]
#[case::program_of_windows(
    "design d for \"p\"\r\nimport \"no/such/file\"as a#b\r\n\r\nx=1\r\n# c\r\n",
    "design d for \"p\"\n\nimport \"no/such/file\" as a #b\n\nx = 1\n# c\n"
)]
fn every_kind_of_text_is_formatted(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(format(text).unwrap(), expected);
}

#[test]
fn program_has_each_file_once() {
    let folder = Folder::new(&[
        (
            "top.fasmpp",
            &program("import \"b.fasmpp\" as b\nimport \"lib/c.fasmpp\"\nx = 1\n"),
        ),
        ("b.fasmpp", &program("import \"lib/../lib/c.fasmpp\"\n")),
        ("lib/c.fasmpp", &program("y = 2\n")),
    ]);
    let program = folder.program();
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
     a.fasmpp imports it on line 2"
)]
#[case::missing_in_an_imported_file(
    &["import \"b.fasmpp\"\n", "\n\nimport \"lib/c.fasmpp\"\n"],
    "lib/c.fasmpp: the file cannot be read: No such file or directory (os error 2). \
     b.fasmpp imports it on line 4"
)]
#[case::syntax_error(
    &["\nimport \"b.fasmpp\"\n", "x = \n"],
    "b.fasmpp: unexpected end of line at line 2, column 5, expected a name, a value, `[` or `(`. \
     a.fasmpp imports it on line 3"
)]
#[case::file_that_imports_itself(
    &["import \"a.fasmpp\"\n"],
    "a.fasmpp: the file imports itself, as a.fasmpp -> a.fasmpp. Remove one of these `import` \
     lines. a.fasmpp imports it on line 2"
)]
#[case::cycle(
    &["import \"b.fasmpp\"\n", "import \"c.fasmpp\" as x\n", "\nimport \"a.fasmpp\"\n"],
    "a.fasmpp: the file imports itself, as a.fasmpp -> b.fasmpp -> c.fasmpp -> a.fasmpp. Remove \
     one of these `import` lines. c.fasmpp imports it on line 3"
)]
#[case::cycle_that_starts_later(
    &["import \"b.fasmpp\"\n", "import \"c.fasmpp\"\n", "import \"b.fasmpp\"\n"],
    "b.fasmpp: the file imports itself, as b.fasmpp -> c.fasmpp -> b.fasmpp. Remove one of \
     these `import` lines. c.fasmpp imports it on line 2"
)]
fn faulty_import_names_the_files(#[case] items: &[&str], #[case] fault: &str) {
    let names = ["a.fasmpp", "b.fasmpp", "c.fasmpp"];
    let texts: Vec<_> = items.iter().map(|items| program(items)).collect();
    let files: Vec<_> = (names.into_iter())
        .zip(texts.iter().map(String::as_str))
        .collect();
    assert_eq!(Folder::new(&files).fault(), fault);
}

#[rstest]
#[case::lines("A\n", "'A' at line 1, column 1")]
#[case::empty("# a\n", "end of line at line 2, column 1")]
fn imported_file_needs_a_header(#[case] text: &str, #[case] place: &str) {
    let main = program("import \"b.fasmpp\"\n");
    let folder = Folder::new(&[("a.fasmpp", &main), ("b.fasmpp", text)]);
    let expected =
        format!("b.fasmpp: unexpected {place}, expected `design`. a.fasmpp imports it on line 2");
    assert_eq!(folder.fault(), expected);
}

#[test]
fn cycle_through_folders_is_a_fault() {
    let folder = Folder::new(&[
        ("top/a.fasmpp", &program("import \"../lib/b.fasmpp\"\n")),
        ("lib/b.fasmpp", &program("import \"../top/a.fasmpp\"\n")),
    ]);
    let error = folder.load().unwrap_err();
    let place = ImportPlace {
        file: folder.path("top/../lib/b.fasmpp"),
        line: 2,
        bytes: 17..41,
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
    let error = load_source(&folder.path(name)).unwrap_err();
    assert_eq!(error.file, folder.path(name));
    assert_eq!(error.imported_by, None);
    assert!(matches!(error.fault, LoadFault::Read(_)), "{error}");
}

#[cfg(unix)]
#[rstest]
#[case::lines("TILE.A\n".to_owned())]
#[case::program(program("x = 1\n"))]
fn main_file_can_be_a_pipe(#[case] text: String) {
    let folder = Folder::new(&[("top.fasmpp", &text)]);
    let (reader, mut writer) = io::pipe().unwrap();
    writer.write_all(text.as_bytes()).unwrap();
    drop(writer);
    let path = PathBuf::from(format!("/dev/fd/{}", reader.as_raw_fd()));
    match (load_source(&path).unwrap(), folder.load().unwrap()) {
        (Source::Program(piped), Source::Program(program)) => {
            assert_eq!(piped.main(), program.main())
        }
        (piped, source) => assert_eq!(piped, source),
    }
}

#[rstest]
#[case::windows("\r\n")]
#[case::old_mac("\r")]
fn every_line_end_is_read(#[case] end: &str, #[values("lib.fasmpp", "top.fasmpp")] name: &str) {
    let text = program("m = SLICE_X0Y0 {\n  A # c\n}\n");
    let main = program("import \"lib.fasmpp\"\n");
    let folder = Folder::new(&[("top.fasmpp", &main), ("lib.fasmpp", "")]);
    fs::write(folder.path(name), text.replace('\n', end)).unwrap();
    let program = folder.program();
    let last = program.files().last().unwrap();
    assert_eq!(
        last.program.to_string(),
        parse_program(&text, FileId(0)).unwrap().to_string()
    );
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
        let open = self.0.get(&identity).map(|text| program(text));
        open.map_or_else(|| fs::read_to_string(path), Ok)
    }
}

#[rstest]
#[case::main_file("lib/top.fasmpp", "x = 5\n", &["x = 5"])]
#[case::imported_file("lib/b.fasmpp", "x = 5\n", &["import \"../lib/b.fasmpp\"", "x = 5"])]
#[case::import_that_only_the_open_text_has(
    "lib/b.fasmpp",
    "import \"c.fasmpp\"\n",
    &["import \"../lib/b.fasmpp\"", "import \"c.fasmpp\"", "c = 3"]
)]
fn open_text_wins_over_the_disk(
    #[case] open: &str,
    #[case] text: &'static str,
    #[case] expected: &[&str],
) {
    let folder = Folder::new(&[
        ("lib/top.fasmpp", &program("import \"../lib/b.fasmpp\"\n")),
        ("lib/b.fasmpp", &program("b = 2\n")),
        ("lib/c.fasmpp", &program("c = 3\n")),
    ]);
    let root = folder.root.path().canonicalize().unwrap();
    let source = Open(HashMap::from([(root.join(open), text)]));
    let program = program_of(load_source_from(&folder.main, source).unwrap());
    assert_eq!(texts(&program), expected);
}

#[test]
fn file_that_is_only_open_is_imported() {
    let folder = Folder::new(&[("top.fasmpp", &program("import \"new.fasmpp\"\n"))]);
    let root = folder.root.path().canonicalize().unwrap();
    let source = Open(HashMap::from([(root.join("new.fasmpp"), "x = 5\n")]));
    let program = program_of(load_source_from(&folder.main, source).unwrap());
    assert_eq!(texts(&program), ["import \"new.fasmpp\"", "x = 5"]);
}
