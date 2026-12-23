use fasm_device::Device;
use fasm_lsp::{ServerError, run};
use ls_types::Uri;
use lsp_server::{Connection, Message, Notification, Request, Response};
use rstest::rstest;
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use std::{fs, thread};
use tempfile::TempDir;

#[path = "../../fasm-device/tests/common/mod.rs"]
mod common;
use common::names::{COLUMN, Names, ROW, SOURCE_FIRST, TWO_TILE};

const HEAD: &str = "fasmpp 2\ndesign d for \"PART\"\n\n";
const HEAD_1: &str = "fasmpp 1\ndesign \"d\" part \"PART\"\n";

/// A Bel with a value of `CLOCK` that it does not have.
const WRONG: &str = "MIX_SITE { CLOCK = BLUE }\n";

/// An editor with a folder of its own and a server on the other end of a channel.
struct Editor {
    connection: Connection,
    server: JoinHandle<Result<(), ServerError>>,
    capabilities: Value,
    folder: TempDir,
    requests: i32,
}

impl Editor {
    fn start(device: Option<Device>, encodings: &[&str]) -> Self {
        let (server_side, connection) = Connection::memory();
        let device = device.map(Arc::new);
        let mut editor = Self {
            connection,
            server: thread::spawn(move || run(&server_side, device)),
            capabilities: Value::Null,
            folder: tempfile::Builder::new().prefix("é b").tempdir().unwrap(),
            requests: 0,
        };
        let general = json!({ "positionEncodings": encodings });
        let params = json!({ "capabilities": { "general": general } });
        editor.capabilities = editor.ask("initialize", params).unwrap()["capabilities"].take();
        editor.tell("initialized", json!({}));
        editor
    }

    fn on(fabric: &Names) -> Self {
        Self::start(Some(fabric.device()), &["utf-16"])
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().canonicalize().unwrap().join(name)
    }

    fn uri(&self, name: &str) -> String {
        let uri = Uri::from_file_path(self.path(name)).unwrap();
        uri.as_str().to_owned()
    }

    fn receive(&self) -> Message {
        let wait = Duration::from_secs(20);
        self.connection.receiver.recv_timeout(wait).unwrap()
    }

    fn tell(&self, method: &str, params: Value) {
        let message = Notification::new(method.to_owned(), params);
        self.connection.sender.send(message.into()).unwrap();
    }

    fn send(&mut self, method: &str, params: Value) -> i32 {
        self.requests += 1;
        let request = Request::new(self.requests.into(), method.to_owned(), params);
        self.connection.sender.send(request.into()).unwrap();
        self.requests
    }

    /// The result or the code of the error. Notifications before it are dropped.
    fn answer(&self, id: i32) -> Result<Value, i32> {
        loop {
            if let Message::Response(Response {
                id: answered,
                response_result,
            }) = self.receive()
                && answered == id.into()
            {
                return response_result.map_err(|error| error.code);
            }
        }
    }

    fn ask(&mut self, method: &str, params: Value) -> Result<Value, i32> {
        let id = self.send(method, params);
        self.answer(id)
    }

    fn open(&self, name: &str, version: i32, text: &str) {
        let uri = self.uri(name);
        let document =
            json!({ "uri": uri, "languageId": "fasmpp", "version": version, "text": text });
        self.tell("textDocument/didOpen", json!({ "textDocument": document }));
    }

    fn change(&self, name: &str, version: i32, changes: Value) {
        let document = json!({ "uri": self.uri(name), "version": version });
        let params = json!({ "textDocument": document, "contentChanges": changes });
        self.tell("textDocument/didChange", params);
    }

    fn close(&self, name: &str) {
        let document = json!({ "uri": self.uri(name) });
        self.tell("textDocument/didClose", json!({ "textDocument": document }));
    }

    /// The next diagnostics of a file, or of one version of it.
    fn diagnostics(&self, name: &str, version: Option<i32>) -> Vec<Value> {
        let uri = self.uri(name);
        loop {
            if let Message::Notification(Notification { method, mut params }) = self.receive()
                && method == "textDocument/publishDiagnostics"
                && params["uri"] == uri
                && (version.is_none() || params["version"] == json!(version))
            {
                return serde_json::from_value(params["diagnostics"].take()).unwrap();
            }
        }
    }

    /// Opens a text whose `§` is a cursor, and asks about that place.
    fn ask_at(&mut self, name: &str, marked: &str, method: &str) -> Value {
        let (text, position) = cursor(marked);
        self.open(name, 1, &text);
        let document = json!({ "uri": self.uri(name) });
        let params = json!({ "textDocument": document, "position": position });
        self.ask(method, params).unwrap()
    }

    /// Asks about the place of the `§` after a change of an open file to this text.
    fn ask_after_change(&mut self, name: &str, marked: &str, method: &str) -> Value {
        let (text, position) = cursor(marked);
        self.change(name, 2, json!([{ "text": text }]));
        let document = json!({ "uri": self.uri(name) });
        let params = json!({ "textDocument": document, "position": position });
        self.ask(method, params).unwrap()
    }

    fn stop(mut self) {
        self.ask("shutdown", Value::Null).unwrap();
        self.tell("exit", Value::Null);
        self.server.join().unwrap().unwrap();
    }
}

fn position(before: &str) -> Value {
    let line = before.matches('\n').count();
    let last = before.rsplit('\n').next().unwrap();
    json!({ "line": line, "character": last.encode_utf16().count() })
}

fn cursor(marked: &str) -> (String, Value) {
    let (before, after) = marked.split_once('§').unwrap();
    (format!("{before}{after}"), position(before))
}

/// The text without its two `§`, and the range between them.
fn range(marked: &str) -> (String, Value) {
    let [before, between, after] = marked.split('§').collect::<Vec<_>>().try_into().unwrap();
    let until = format!("{before}{between}");
    let range = json!({ "start": position(before), "end": position(&until) });
    (format!("{until}{after}"), range)
}

fn codes(diagnostics: &[Value]) -> Vec<&str> {
    let codes = diagnostics.iter().map(|found| found["code"].as_str());
    codes.map(Option::unwrap).collect()
}

#[rstest]
#[case::syntax(format!("{HEAD}n = [\n  A.Z §B.Z§\n]\n"), "syntax", 1)]
#[case::text(format!("{HEAD}§TILE.CLOCK[1:3]§\n"), "invalid-text", 1)]
#[case::first_line_of_a_statement(format!("{HEAD}macro m(a: Int) {{\n}}\n§m(§\n  1,\n)\n"), "unnamed-instance", 1)]
#[case::header("fasmpp 2\ndesign d for §\"other\"§\n".to_owned(), "wrong-part", 1)]
#[case::comment_after_the_version("fasmpp 2# note\ndesign d for §\"other\"§\n".to_owned(), "wrong-part", 1)]
#[case::option(format!("{HEAD}MIX_SITE {{ CLOCK = §BLUE§ }} # é\n"), "unknown-option", 1)]
#[case::missing_file(format!("{HEAD}§import \"none.fasmpp\"§\n"), "load", 1)]
#[case::file_that_imports_itself(format!("{HEAD}§import \"main.fasmpp\"§\n"), "load", 1)]
#[case::gap(format!("{HEAD}§PAD_SITE.Z ~> TILE/MEET§\n"), "open-gap", 3)]
#[case::version_1_syntax("fasmpp 1\ndesign \"d\" part \"PART\"\ninst §x§\n".to_owned(), "syntax", 1)]
#[case::version_1_statement("fasmpp 1\ndesign \"d\" part \"PART\"\n§inst \"p\" MIX at PAD_SITE {§\n}\n".to_owned(), "wrong-site-type", 1)]
#[case::plain_fasm("§TILE.NONE§\n".to_owned(), "unknown-feature", 1)]
fn a_fault_is_at_its_place(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] marked: String,
    #[case] code: &str,
    #[case] severity: u32,
) {
    let (text, range) = range(&fabric.fill(&marked));
    let editor = Editor::on(&fabric);
    editor.open("main.fasmpp", 1, &text);
    let found = editor.diagnostics("main.fasmpp", Some(1));
    assert_eq!(codes(&found), [code], "{found:?}");
    assert_eq!(
        (&found[0]["range"], &found[0]["severity"]),
        (&range, &json!(severity))
    );
    editor.stop();
}

#[rstest]
#[case::utf_16(&["utf-16"], "utf-16", 8)]
#[case::utf_8(&["utf-16", "utf-8"], "utf-8", 11)]
#[case::no_word_about_it(&[], "utf-16", 8)]
fn a_column_counts_in_the_agreed_encoding(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] encodings: &[&str],
    #[case] agreed: &str,
    #[case] start: u32,
) {
    let editor = Editor::start(Some(fabric.device()), encodings);
    assert_eq!(editor.capabilities["positionEncoding"], agreed);
    editor.open("main.fasmpp", 1, "A.B # é😀\n{ é = \"1\" }\n");
    let found = editor.diagnostics("main.fasmpp", Some(1));
    assert_eq!(
        found[0]["range"]["start"],
        json!({ "line": 1, "character": 2 })
    );
    let place = json!({ "line": 0, "character": start });
    let changes = json!([
        { "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 2, "character": 0 } }, "text": "" },
        { "range": { "start": place, "end": place }, "text": "\n\"" },
    ]);
    editor.change("main.fasmpp", 2, changes);
    let found = editor.diagnostics("main.fasmpp", Some(2));
    assert_eq!(
        found[0]["range"]["start"],
        json!({ "line": 1, "character": 0 })
    );
    editor.stop();
}

#[rstest]
fn a_fault_goes_when_the_text_is_right(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let editor = Editor::on(&fabric);
    let text = fabric.fill(&format!("{HEAD}{WRONG}"));
    editor.open("main.fasmpp", 1, &text);
    let found = editor.diagnostics("main.fasmpp", Some(1));
    assert_eq!(codes(&found), ["unknown-option"]);
    let (_, range) = range(&text.replace("BLUE", "§BLUE§"));
    editor.change(
        "main.fasmpp",
        2,
        json!([{ "range": range, "text": "RISING" }]),
    );
    assert!(editor.diagnostics("main.fasmpp", Some(2)).is_empty());
    editor.stop();
}

#[rstest]
#[case::by_itself("")]
#[case::with_a_prefix(" as lib")]
fn a_fault_of_an_imported_file_is_in_that_file(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] prefix: &str,
    #[values(false, true)] is_open: bool,
) {
    let editor = Editor::on(&fabric);
    let (library, range) =
        range(&fabric.fill(&format!("{HEAD}{}", WRONG.replace("BLUE", "§BLUE§"))));
    fs::write(editor.path("lib.fasmpp"), library).unwrap();
    if is_open {
        editor.open("lib.fasmpp", 1, &fabric.fill(HEAD));
        assert!(editor.diagnostics("lib.fasmpp", Some(1)).is_empty());
    }
    let main = fabric.fill(&format!("{HEAD}import \"lib.fasmpp\"{prefix}\n"));
    editor.open("main.fasmpp", 1, &main);
    if is_open {
        assert!(editor.diagnostics("main.fasmpp", Some(1)).is_empty());
        editor.close("lib.fasmpp");
    }
    let found = editor.diagnostics("lib.fasmpp", None);
    assert_eq!(
        (codes(&found), &found[0]["range"]),
        (vec!["unknown-option"], &range)
    );
    editor.change("main.fasmpp", 2, json!([{ "text": fabric.fill(HEAD) }]));
    assert!(editor.diagnostics("lib.fasmpp", None).is_empty());
    editor.stop();
}

#[rstest]
fn a_design_that_two_files_show_has_each_fault_once(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
) {
    let editor = Editor::on(&fabric);
    let library = fabric.fill(&format!("{HEAD}{WRONG}"));
    fs::write(editor.path("lib.fasmpp"), library).unwrap();
    for name in ["a.fasmpp", "b.fasmpp"] {
        editor.open(
            name,
            1,
            &fabric.fill(&format!("{HEAD}import \"lib.fasmpp\"\n")),
        );
        editor.diagnostics(name, Some(1));
    }
    editor.close("a.fasmpp");
    editor.open(
        "lib.fasmpp",
        7,
        &fs::read_to_string(editor.path("lib.fasmpp")).unwrap(),
    );
    assert_eq!(editor.diagnostics("lib.fasmpp", Some(7)).len(), 1);
    editor.stop();
}

#[rstest]
fn a_fault_of_a_call_is_in_the_macro_and_names_the_calls(#[values(COLUMN, ROW)] fabric: Names) {
    let marked = format!(
        "{HEAD}macro m(at: Bel) {{\n  at {{ CLOCK = §BLUE§ }}\n}}\n\
         macro pair(at: Bel) {{\n  for i in 0..2 {{\n    a[i] = m(at ~+ STRIDE * i)\n  }}\n}}\n\
         u = pair(MIX1)\n"
    );
    let (text, fault) = range(&fabric.fill(&marked));
    let editor = Editor::on(&fabric);
    editor.open("main.fasmpp", 1, &text);
    let found = editor.diagnostics("main.fasmpp", Some(1));
    assert_eq!(codes(&found), ["unknown-option"]);
    let calls: Vec<_> = ["a[i] = m(at ~+ STRIDE * i)", "u = pair(MIX1)"]
        .map(|call| {
            let call = fabric.fill(call);
            let (_, range) = range(&text.replace(&call, &format!("§{call}§")));
            json!({ "uri": editor.uri("main.fasmpp"), "range": range })
        })
        .into();
    assert_eq!(found[0]["range"], fault);
    let related = found[0]["relatedInformation"].as_array().unwrap();
    let places: Vec<_> = related
        .iter()
        .map(|related| related["location"].clone())
        .collect();
    assert_eq!(places, calls);
    editor.stop();
}

#[rstest]
fn a_request_does_not_wait_for_an_evaluation(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let mut editor = Editor::on(&fabric);
    let text = fabric.fill(&format!("{HEAD}for i in 0..1_000_000 {{\n}}\n"));
    editor.open("main.fasmpp", 1, &text);
    let params = json!({ "textDocument": { "uri": editor.uri("main.fasmpp") } });
    editor.send("textDocument/semanticTokens/full", params);
    let answer = loop {
        match editor.receive() {
            Message::Response(answer) => break answer,
            message => assert!(
                !format!("{message:?}").contains("publishDiagnostics"),
                "the evaluation is faster than the answer"
            ),
        }
    };
    assert!(answer.response_result.is_ok());
    assert!(editor.diagnostics("main.fasmpp", Some(1)).is_empty());
    editor.stop();
}

const TOP: &str = "\
import \"lib.fasmpp\" as cpu
macro cell<K: Int>(at: Bel<MIX>) {
  mix = at {
    TABLE.LOW = I0
  }
  ci = mix.I0
}
fn twice(n: Int) -> Int {
  return n * 2
}
for i in 0..2 {
  u[i] = cell<twice(i)>(MIX1 ~+ STRIDE * i)
  if i > 0 {
    u[i - 1].mix.O ~> u[i].ci
  }
}
pad = PAD1 {}
n = pad.Z ~> cpu.v.a
n ~> [u[0].ci,
  cpu.v.b.I1]
place.pad = PAD2
place.pad.Z ~> cpu.stage(MIX3)
";

const LIBRARY: &str = "\
macro stage(at: Bel) {
  b = at {}
  a = b.I0
}
v = stage(MIX4)
";

/// `use_of` and `definition` are parts of a file with a `§` in the word.
#[rstest]
#[case::import_path("import \"l§ib", "lib.fasmpp", "fasmpp 2")]
#[case::imported_file("cp§u.v.a", "main.fasmpp", "as §cpu§")]
#[case::parameter("mix = a§t", "main.fasmpp", "(§at§: Bel")]
#[case::own_name("§n = pad", "main.fasmpp", "\n§n§ = pad")]
#[case::cell("ci = mi§x.I0", "main.fasmpp", "§mix§ = at")]
#[case::macro_name("= ce§ll<", "main.fasmpp", "macro §cell§<K")]
#[case::function("<tw§ice", "main.fasmpp", "fn §twice§")]
#[case::variable_of_a_loop("[i§ - 1]", "main.fasmpp", "for §i§ in")]
#[case::group("~> u§[i].ci", "main.fasmpp", "§u§[i] = cell")]
#[case::net("\n§n ~>", "main.fasmpp", "\n§n§ = pad")]
#[case::name_in_an_instance("~> u[i].§ci", "main.fasmpp", "§ci§ = mix.I0")]
#[case::name_in_the_second_line_of_a_list("cpu.v.§b.I1", "lib.fasmpp", "§b§ = at")]
#[case::name_in_an_imported_file("cpu.§v.a", "lib.fasmpp", "§v§ = stage")]
#[case::name_with_steps("place.§pad.Z", "main.fasmpp", "§place.pad§ = PAD2")]
#[case::macro_of_an_imported_file("cpu.§stage", "lib.fasmpp", "macro §stage§")]
fn a_name_leads_to_its_definition(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] use_of: &str,
    #[case] file: &str,
    #[case] definition: &str,
) {
    let mut editor = Editor::on(&fabric);
    let texts = [("main.fasmpp", TOP), ("lib.fasmpp", LIBRARY)]
        .map(|(name, text)| (name, fabric.fill(&format!("{HEAD}{text}"))));
    fs::write(editor.path("lib.fasmpp"), &texts[1].1).unwrap();
    let mark = |text: &str, marked: &str| {
        let marked = fabric.fill(marked);
        let plain = marked.replace('§', "");
        assert!(text.contains(&plain), "{plain} is not in {text}");
        text.replacen(&plain, &marked, 1)
    };
    let main = mark(&texts[0].1, use_of);
    let found = editor.ask_at("main.fasmpp", &main, "textDocument/definition");
    let text = &texts.iter().find(|(name, _)| *name == file).unwrap().1;
    let expected = match definition.contains('§') {
        true => range(&mark(text, definition)).1,
        false => json!({ "start": position(""), "end": position("") }),
    };
    assert_eq!(found, json!({ "uri": editor.uri(file), "range": expected }));
    editor.stop();
}

/// A word that no definition is for.
#[rstest]
#[case::library("loc§(MIX1")]
#[case::tile("X = §TILE1")]
#[case::pin("PAD1.Z§")]
fn a_name_of_the_device_or_the_library_has_no_definition(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] marked: &str,
) {
    let mut editor = Editor::on(&fabric);
    let marked = fabric.fill(&format!("{HEAD}x = {}", marked.replace("X = ", "")));
    let found = editor.ask_at("main.fasmpp", &marked, "textDocument/definition");
    assert_eq!(found, Value::Null);
    editor.stop();
}

#[rstest]
fn a_pin_of_version_1_leads_to_its_instance(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let mut editor = Editor::on(&fabric);
    let marked = "inst §\"m\"§ MIX at MIX_SITE {\n}\nnet \"n\" {\n  outpin \"m\" O\n}\n";
    let (text, expected) = range(&fabric.fill(&format!("{HEAD_1}{marked}")));
    let marked = text.replace("outpin \"m", "outpin \"§m");
    let found = editor.ask_at("main.fasmpp", &marked, "textDocument/definition");
    assert_eq!(found["range"], expected);
    editor.stop();
}

#[rstest]
#[case::in_the_text("p§ad.Z ~> TILE/MEET\n", "§pad§ = PAD_SITE")]
#[case::in_the_evaluation("u.q§ ~> TILE/MEET\n", "§q§ = MIX_SITE.O")]
fn a_definition_moves_with_the_text(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] use_of: &str,
    #[case] definition: &str,
) {
    let mut editor = Editor::on(&fabric);
    let before = "macro m() {\n  q = MIX_SITE.O\n}\nu = m()\npad = PAD_SITE {}\n";
    let text = fabric.fill(&format!("{HEAD}{before}{}", use_of.replace('§', "")));
    editor.open("main.fasmpp", 1, &text);
    editor.diagnostics("main.fasmpp", Some(1));
    let marked = fabric.fill(&format!("{HEAD}x = = \"\n{before}{use_of}"));
    let found = editor.ask_after_change("main.fasmpp", &marked, "textDocument/definition");
    let definition = fabric.fill(definition);
    let text = marked.replace('§', "");
    let (_, expected) = range(&text.replace(&definition.replace('§', ""), &definition));
    assert_eq!(found["range"], expected);
    editor.stop();
}

const MACROS: &str = "\
macro cell(at: Bel<MIX>) {
  mix = at {
    CLOCK = RISING
    TABLE = 8'h2D
    LEVEL = \"1.8\" { cell = \"u/ff\" }
  }
  d = mix.I0
  q = mix.O
}
macro line<M: Macro, N: Int>(base: Bel) {
  for i in 0..N {
    s[i] = M(base ~+ STRIDE * i)
  }
}
macro none(at: Bel<MIX>) {
  mix = at {}
}
l = line<cell, 2>(MIX1)
one = cell(MIX4)
pad = PAD1 {}
n = pad.Z ~> one.d
word = \"é\"
mask = 8'h0F
size = len([1, 2])
";

/// The first is a part of `MACROS` with a `§` in the word. The text of the hover has the others.
#[rstest]
#[case::parameter("line<M: Macro, §N: Int>", &["```fasmpp\nN: Int = 2\n```"])]
#[case::parameter_with_several_values("§at: Bel<MIX>) {\n  mix = at {\n    C", &["at: Bel<MIX>\n", "First values in 3 calls: `MIX1`, `MIX2`, `MIX4`"])]
#[case::parameter_without_a_call("none(§at", &["```fasmpp\nat: Bel<MIX>\n```"])]
#[case::macro_parameter("line<§M", &["M: Macro = cell"])]
#[case::variable_of_a_loop("for §i in", &["i: Int\n", "First values in 1 call: `0`, `1`"])]
#[case::macro_name("l = l§ine", &["```fasmpp\nmacro line<M: Macro, N: Int>(base: Bel)\n```"])]
#[case::library_function("§len([1", &["len(of: List) -> Int", "\n\nThe number of items"])]
#[case::cell("pa§d = PAD1", &["pad: Bel<PAD> = PAD1", "Bel `PAD1` of type `PAD`, in tile `TILE1`", "Inputs: `D`", "Outputs: `Z`"])]
#[case::settings_of_a_bel("cell(MIX4§)", &["MIX4: Bel<MIX>\n", "Settings: `CLOCK`, `TABLE`, `LEVEL`", "LUT outputs: `TABLE.LOW`"])]
#[case::setting("CLO§CK", &["Setting `CLOCK`: `RISING`, `FALLING`"])]
#[case::option("RIS§ING", &["Setting `CLOCK`: `RISING`, `FALLING`"])]
#[case::option_with_quotes("\"1§.8\"", &["Setting `LEVEL`: `\"1.0\"`, `\"1.8\"`"])]
#[case::number("8'h2§D", &["Setting `TABLE`: a number of 8 bits"])]
#[case::pin("pad.§Z", &["pad.Z: Pin = PAD1.Z", "Output `Z` of Bel `PAD1` of type `PAD`"])]
#[case::name_of_an_instance("one.§d", &["one.d: Pin = MIX4.I0", "Input `I0`"])]
#[case::instance("one§ = ", &["one: Instance = cell(MIX4)"])]
#[case::net("§n = pad", &["n: Net", "The driver is `PAD1.Z`"])]
#[case::text("wo§rd", &["word: Str = \"é\""])]
#[case::bits("ma§sk", &["mask: Bits = 8'hF"])]
fn hover_tells_the_type_and_the_value(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] marked: &str,
    #[case] expected: &[&str],
) {
    let mut editor = Editor::on(&fabric);
    let (text, marked) = (fabric.fill(&format!("{HEAD}{MACROS}")), fabric.fill(marked));
    let plain = marked.replace('§', "");
    assert!(text.contains(&plain), "{plain} is not in {text}");
    let marked = text.replacen(&plain, &marked, 1);
    let found = editor.ask_at("main.fasmpp", &marked, "textDocument/hover");
    let value = found["contents"]["value"].as_str().unwrap();
    for part in expected {
        let part = fabric.fill(part);
        assert!(value.contains(&part), "{part} is not in {value}");
    }
    editor.stop();
}

#[rstest]
#[case::wire("x = TILE/TW§IN0\n", "```fasmpp\nTILE/TWIN0: Wire\n```")]
#[case::pip(
    "TILE/TWIN0 -> TA§P\n",
    "PIP `TILE/TWIN0 -> TAP`\n\n```fasm\nTILE.TWIN0>TAP\n```"
)]
#[case::permanent_pip(
    "PAD_SITE.Z -> TILE/PAD_OUT -> §TWIN0\n",
    "PIP `TILE/PAD_OUT -> TWIN0` has no features, because it is a permanent connection"
)]
#[case::version_1_site(
    "inst \"m\" MIX at MIX_SIT§E {\n}\n",
    "Site `MIX_SITE` of type `MIX`, in tile `TILE` of type `KIND`"
)]
#[case::version_1_pip(
    "net \"n\" {\n  pip TILE TWIN0 -> §MEET\n}\n",
    "PIP `TILE TWIN0 -> MEET`\n\n```fasm\nTILE.TWIN0>MEET\n```"
)]
fn hover_tells_what_the_device_has(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] marked: &str,
    #[case] expected: &str,
) {
    let head = match marked.contains('"') {
        true => HEAD_1,
        false => HEAD,
    };
    let mut editor = Editor::on(&fabric);
    let marked = match marked.contains("MIX_SIT§E") {
        true => fabric.fill(&marked.replace("MIX_SIT§E", "§MIX_SITE")),
        false => fabric.fill(marked),
    };
    let marked = format!("{}{marked}", fabric.fill(head));
    let found = editor.ask_at("main.fasmpp", &marked, "textDocument/hover");
    let value = found["contents"]["value"].as_str().unwrap();
    let expected = fabric.fill(expected);
    assert!(value.contains(&expected), "{expected} is not in {value}");
    editor.stop();
}

const LIBRARY_NAMES: &str = "loc tile region bels wires pips bel wire pin name \
                             kind str len div mod prohibit";

/// The text with `marked` at its end does not parse, so the values come from the text before.
/// After `...`, only the library and the device follow.
#[rstest]
#[case::name("x = §", "cell line none l one pad n word mask size ...")]
#[case::part_of_a_name("x = wo§", "word")]
#[case::tile("x = TILE1§", "TILE1")]
#[case::pin_of_a_cell("pad.§", "D Z")]
#[case::pin_of_a_bel("PAD2.§", "D Z")]
#[case::names_of_an_instance("one.§", "d mix q")]
#[case::names_after_an_index("l.s[1].§", "d mix q")]
#[case::end_of_a_list("m = pad.Z ~> [one.d,\n  one.m§", "mix")]
#[case::wire("x = TILE1/ME§", "MEET")]
#[case::next_step("m = TILE1/TWIN0 -> TWIN1 -> TA§", "TAP")]
#[case::kind_of_bel("macro c(at: Bel<MI§", "MIX")]
#[case::type_of_a_parameter(
    "macro c(at: §",
    "Int Bool Str Bits Loc Offset Bel Wire Pip Pin Net Macro Instance List"
)]
#[case::type_of_a_result("fn f() -> L§", "Loc List")]
#[case::new_name("for §", "")]
#[case::keyword_of_a_loop("for k §", "in")]
#[case::name_in_a_loop(
    "for k in 0..4 {\n  x[k] = §",
    "cell line none l one pad n word mask size k ..."
)]
#[case::setting("MIX3 {\n  §", "CLOCK TABLE LEVEL TABLE.LOW TABLE.HIGH for if")]
#[case::part_of_a_setting("MIX3 {\n  TABLE.L§", "TABLE.LOW")]
#[case::option(
    "m = MIX3 {\n  CLOCK = §",
    "RISING FALLING cell line none l one pad n word mask size m ..."
)]
#[case::option_with_quotes("m = MIX3 {\n  LEVEL = \"1.§", "\"1.0\" \"1.8\"")]
#[case::input_of_a_lut("m = MIX3 {\n  TABLE.LOW = I0 & I§", "I0 I1")]
#[case::setting_of_a_parameter("macro c(at: Bel<MIX>) {\n  at {\n    C§", "CLOCK")]
#[case::pin_of_a_parameter("macro c(at: Bel<PAD>) {\n  a = at.§", "D Z")]
#[case::comment("# pad.§", "")]
#[case::number("x = 1§", "")]
fn completion_offers_what_fits(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] marked: &str,
    #[case] expected: &str,
) {
    let mut editor = Editor::on(&fabric);
    let before = fabric.fill(&format!("{HEAD}{MACROS}"));
    editor.open("main.fasmpp", 1, &before);
    editor.diagnostics("main.fasmpp", Some(1));
    let marked = format!("{before}{}\n", fabric.fill(marked));
    let found = editor.ask_after_change("main.fasmpp", &marked, "textDocument/completion");
    let items = found["items"].as_array().map_or(&[][..], Vec::as_slice);
    let labels = items.iter().map(|item| item["label"].as_str().unwrap());
    let mut labels = labels.collect::<Vec<_>>();
    let expected = fabric.fill(expected);
    let names = match expected.strip_suffix(" ...") {
        Some(names) => {
            let library = labels.iter().position(|label| *label == "loc").unwrap();
            let functions = LIBRARY_NAMES.split_whitespace();
            assert!(
                labels
                    .drain(library..)
                    .zip(functions)
                    .all(|(label, name)| label == name)
            );
            names
        }
        None => &expected,
    };
    assert_eq!(labels, names.split_whitespace().collect::<Vec<_>>());
    editor.stop();
}

#[rstest]
#[case::by_its_own_name(COLUMN, "x = MIX§", "MIX0 MIX1 MIX2 MIX3 MIX4")]
#[case::after_its_tile(ROW, "x = TILE2.§", "A `A.FF` M P")]
fn completion_offers_the_bels(#[case] fabric: Names, #[case] marked: &str, #[case] expected: &str) {
    let mut editor = Editor::on(&fabric);
    let marked = fabric.fill(&format!(
        "{HEAD}{marked}
"
    ));
    let found = editor.ask_at("main.fasmpp", &marked, "textDocument/completion");
    let items = found["items"].as_array().unwrap().iter();
    let labels: Vec<_> = items.map(|item| item["label"].as_str().unwrap()).collect();
    assert_eq!(labels, fabric.fill(expected).split(' ').collect::<Vec<_>>());
    editor.stop();
}

#[rstest]
#[case::name("x = w§ord", "word", "Str = \"é\"")]
#[case::macro_name("x = no§ne", "none", "macro none(at: Bel<MIX>)")]
#[case::library_function(
    "x = pro§hibit",
    "prohibit",
    "prohibit(what: Bel | Wire | Pip | List<Bel | Wire | Pip>)"
)]
#[case::pin("x = pad.Z§", "Z", "output")]
#[case::setting("PAD2 {}\nMIX2 {\n  CLO§CK", "CLOCK", "RISING, FALLING")]
#[case::tile("x = TILE1§", "TILE1", "KIND1")]
fn completion_tells_what_an_item_is(
    #[values(COLUMN, ROW)] fabric: Names,
    #[case] marked: &str,
    #[case] label: &str,
    #[case] detail: &str,
) {
    let mut editor = Editor::on(&fabric);
    let before = fabric.fill(&format!("{HEAD}{MACROS}"));
    editor.open("main.fasmpp", 1, &before);
    let marked = format!("{before}{}\n", fabric.fill(marked));
    let found = editor.ask_after_change("main.fasmpp", &marked, "textDocument/completion");
    let mut items = found["items"].as_array().unwrap().iter();
    let item = items
        .find(|item| item["label"] == fabric.fill(label))
        .unwrap();
    let detail = detail.replace(
        "KIND1",
        fabric
            .device()
            .tile_type_name(fabric.device().tile(&fabric.fill("TILE1")).unwrap()),
    );
    assert_eq!(item["detail"], detail);
    editor.stop();
}

#[rstest]
#[case::site("inst \"x\" MIX at MIX_SITE§", "MIX_SITE")]
#[case::pin(
    "inst \"p\" PAD at PAD_SITE {\n}\nnet \"n\" {\n  outpin \"p\" §",
    "D Z"
)]
#[case::other_place("inst \"x\" §", "")]
fn completion_knows_version_1(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] marked: &str,
    #[case] expected: &str,
) {
    let mut editor = Editor::on(&fabric);
    let marked = fabric.fill(&format!("{HEAD_1}{marked}\n"));
    let found = editor.ask_at("main.fasmpp", &marked, "textDocument/completion");
    let items = found["items"].as_array().map_or(&[][..], Vec::as_slice);
    let labels = items.iter().map(|item| item["label"].as_str().unwrap());
    let labels: Vec<_> = labels.collect();
    assert_eq!(
        labels,
        fabric.fill(expected).split_whitespace().collect::<Vec<_>>()
    );
    editor.stop();
}

#[rstest]
#[case::other_spaces(
    HEAD,
    "mix   = MIX_SITE  { CLOCK=RISING } # é\n",
    "mix = MIX_SITE {\n  CLOCK = RISING\n} # é\n"
)]
#[case::already_formatted(HEAD, "mix = MIX_SITE {}\n", "mix = MIX_SITE {}\n")]
#[case::syntax_fault(HEAD, "inst   mix\n", "inst   mix\n")]
#[case::version_1(
    HEAD_1,
    "inst   \"m\" MIX at MIX_SITE {\n}\n",
    "inst \"m\" MIX at MIX_SITE {\n}\n"
)]
fn format_gives_the_text_of_the_writer(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] head: &str,
    #[case] statements: &str,
    #[case] formatted: &str,
) {
    let mut editor = Editor::on(&fabric);
    let text = fabric.fill(&format!("{head}{statements}"));
    let expected = fabric.fill(&format!("{head}{formatted}"));
    editor.open("main.fasmpp", 1, &text);
    let document = json!({ "uri": editor.uri("main.fasmpp") });
    let options = json!({ "tabSize": 2, "insertSpaces": true });
    let params = json!({ "textDocument": document, "options": options });
    let edits = editor
        .ask("textDocument/formatting", params.clone())
        .unwrap();
    assert_eq!(edits.as_array().unwrap().is_empty(), text == expected);
    let changes: Vec<_> = (edits.as_array().unwrap().iter())
        .map(|edit| json!({ "range": edit["range"], "text": edit["newText"] }))
        .collect();
    editor.change("main.fasmpp", 2, changes.into());
    let edits = editor.ask("textDocument/formatting", params).unwrap();
    assert_eq!(edits, json!([]));
    editor.stop();
}

/// Each token as its line, its column, its length and its type with the modifiers.
fn highlighted(editor: &mut Editor, name: &str) -> Vec<(u64, u64, u64, String)> {
    let params = json!({ "textDocument": { "uri": editor.uri(name) } });
    let found = editor.ask("textDocument/semanticTokens/full", params);
    let legend = &editor.capabilities["semanticTokensProvider"]["legend"];
    let (types, modifiers) = (&legend["tokenTypes"], &legend["tokenModifiers"]);
    let numbers: Vec<u64> = serde_json::from_value(found.unwrap()["data"].take()).unwrap();
    let (mut line, mut column) = (0, 0);
    let tokens = numbers.chunks(5).map(|token| {
        column = if token[0] == 0 { column } else { 0 } + token[1];
        line += token[0];
        let mut kind = types[token[3] as usize].as_str().unwrap().to_owned();
        for (bit, modifier) in modifiers.as_array().unwrap().iter().enumerate() {
            if token[4] >> bit & 1 == 1 {
                kind += &format!(".{}", modifier.as_str().unwrap());
            }
        }
        (line, column, token[2], kind)
    });
    tokens.collect()
}

/// The word of each token with its type and its modifiers.
fn roles(editor: &mut Editor, name: &str, text: &str) -> String {
    let tokens = highlighted(editor, name);
    let lines: Vec<&str> = text.lines().collect();
    let words = tokens.iter().map(|(line, column, length, kind)| {
        let word: String = lines[*line as usize]
            .chars()
            .skip(*column as usize)
            .take(*length as usize)
            .collect();
        format!("{word}:{kind}")
    });
    words.collect::<Vec<_>>().join(" ")
}

#[rstest]
#[case::utf_16(
    &["utf-16"],
    "A.B # é😀\nd = \"é😀\" x\n",
    &[(0, 0, 3, "property"), (0, 4, 5, "comment"), (1, 0, 1, "property"), (1, 2, 1, "operator"), (1, 4, 5, "string"), (1, 10, 1, "decorator")]
)]
#[case::utf_8(
    &["utf-8"],
    "A.B # é😀\nd = \"é😀\" x\n",
    &[(0, 0, 3, "property"), (0, 4, 8, "comment"), (1, 0, 1, "property"), (1, 2, 1, "operator"), (1, 4, 8, "string"), (1, 13, 1, "decorator")]
)]
fn highlighting_is_of_the_last_text(
    #[values(None, Some(TWO_TILE))] fabric: Option<Names>,
    #[case] encodings: &[&str],
    #[case] text: &str,
    #[case] expected: &[(u64, u64, u64, &str)],
) {
    let mut editor = Editor::start(fabric.map(|fabric| fabric.device()), encodings);
    editor.open("main.fasmpp", 1, HEAD);
    editor.change("main.fasmpp", 2, json!([{ "text": text }]));
    let found = highlighted(&mut editor, "main.fasmpp");
    let found: Vec<_> = (found.iter())
        .map(|(line, column, length, kind)| (*line, *column, *length, kind.as_str()))
        .collect();
    assert_eq!(found, expected);
    editor.stop();
}

/// The words have the same roles with and without a device.
#[rstest]
#[case::macro_and_function(
    "macro m<N: Int>(at: Bel<MIX>) {\nx = at { CLOCK = RISING }\n}\nfn f(n: Int) -> Int {\nreturn n + 1\n}\n",
    "macro:keyword m:macro N:parameter Int:type at:parameter Bel:type MIX:type \
     x:variable.cell =:operator at:parameter CLOCK:property =:operator RISING:enumMember \
     fn:keyword f:function n:parameter Int:type ->:operator Int:type return:keyword \
     n:parameter +:operator 1:number"
)]
#[case::bits_and_equality(
    "macro m<A: Bool>(at: Bel, n: Bits) {\n}\nu = m<i == 0>(TILE1.MIX, 8'hFF)\n",
    "macro:keyword m:macro A:parameter Bool:type at:parameter Bel:type n:parameter Bits:type \
     u:variable.instance =:operator m:macro i:variable ==:operator 0:number TILE1:namespace \
     MIX:struct 8'hFF:number"
)]
#[case::uses(
    "import \"l\" as lib\nmacro m(at: Bel) {\n}\nu = m(TILE1.MIX)\nk = u.x ~+ (0, 3)\nn = lib.y.Z ~> u.d\nif k == true {\n}\n",
    "import:keyword \"l\":string as:keyword lib:variable macro:keyword m:macro at:parameter \
     Bel:type u:variable.instance =:operator m:macro TILE1:namespace MIX:struct k:variable \
     =:operator u:variable.instance x:property ~+:operator 0:number 3:number \
     n:variable.net =:operator lib:variable y:property Z:property ~>:keyword.gap \
     u:variable.instance d:property if:keyword k:variable ==:operator true:keyword"
)]
#[case::links_and_wires(
    "TILE1/TWIN0 -> TAP ~> TILE1/MEET # é\n1'b0 ~> TILE1/TAP\n",
    "TILE1:namespace TWIN0:property.wire ->:operator.link TAP:property.wire ~>:keyword.gap \
     TILE1:namespace MEET:property.wire #_é:comment 1'b0:number ~>:keyword.gap TILE1:namespace \
     TAP:property.wire"
)]
#[case::feature_and_annotation(
    "TILE1.MUX.A[3] = 1 { cell = \"q\" }\n",
    "TILE1:namespace MUX:property A:property 3:number =:operator 1:number cell:decorator \
     =:operator \"q\":string"
)]
#[case::faults_beside_right_lines(
    "x = = (3\nmacro m( {\ny = k(\n}\nn = TILE1/A ->\nfor i in {\nz[i] = 1\n}\n\"open\n",
    "x:variable =:operator =:operator 3:number macro:keyword m:macro y:variable =:operator \
     k:macro n:variable.net =:operator TILE1:namespace A:property.wire ->:operator.link \
     for:keyword i:variable in:keyword z:variable i:variable =:operator 1:number \"open:string"
)]
fn each_word_has_its_role(
    #[values(COLUMN, ROW)] fabric: Names,
    #[values(false, true)] has_device: bool,
    #[case] statements: &str,
    #[case] expected: &str,
) {
    let device = has_device.then(|| fabric.device());
    let mut editor = Editor::start(device, &["utf-16"]);
    let text = fabric.fill(&format!("{HEAD}{statements}"));
    editor.open("main.fasmpp", 1, &text);
    let found = roles(&mut editor, "main.fasmpp", &text).replace("# é", "#_é");
    let head = fabric
        .fill("fasmpp:keyword 2:number design:keyword d:variable for:keyword \"PART\":string");
    let found = found.strip_prefix(&head).unwrap().trim_start();
    assert_eq!(found, fabric.fill(expected));
    editor.stop();
}

#[rstest]
fn without_a_device_there_are_syntax_faults_and_definitions(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
) {
    let mut editor = Editor::start(None, &[]);
    let has = |name: &str| editor.capabilities.get(name).is_some();
    assert!(has("definitionProvider") && has("documentFormattingProvider"));
    assert!(!has("hoverProvider") && !has("completionProvider"));
    let Message::Notification(log) = editor.receive() else {
        panic!("the first message is the log message");
    };
    assert_eq!(log.method, "window/logMessage");
    assert!(log.params["message"].as_str().unwrap().contains("--chipdb"));
    editor.open("fault.fasmpp", 1, "fasmpp 2\ndesign d for \"P\"\nnet =\n");
    assert_eq!(
        codes(&editor.diagnostics("fault.fasmpp", Some(1))),
        ["syntax"]
    );
    let marked = fabric.fill(&format!(
        "{HEAD}mix = MIX_SITE {{ NONE = 1 }}\nx = §mix.O\n"
    ));
    editor.open("main.fasmpp", 1, &marked.replace('§', ""));
    assert!(editor.diagnostics("main.fasmpp", Some(1)).is_empty());
    let found = editor.ask_after_change("main.fasmpp", &marked, "textDocument/definition");
    assert_eq!(
        found["range"]["start"],
        json!({ "line": 3, "character": 0 })
    );
    editor.stop();
}

#[rstest]
#[case::unknown_method("textDocument/rename", json!({}), -32601)]
#[case::faulty_parameters("textDocument/hover", json!({}), -32602)]
#[case::closed_file(
    "textDocument/hover",
    json!({ "textDocument": { "uri": "file:///none" }, "position": { "line": 0, "character": 0 } }),
    -32602
)]
fn a_request_that_the_server_cannot_answer_is_refused(
    #[case] method: &str,
    #[case] params: Value,
    #[case] code: i32,
) {
    let mut editor = Editor::start(None, &[]);
    assert_eq!(editor.ask(method, params), Err(code));
    editor.stop();
}

#[rstest]
#[case::exit_without_shutdown(true)]
#[case::closed_connection(false)]
fn an_editor_that_leaves_stops_the_server(#[case] says_exit: bool) {
    let editor = Editor::start(None, &[]);
    if says_exit {
        editor.tell("exit", Value::Null);
    }
    let Editor {
        connection, server, ..
    } = editor;
    drop(connection);
    assert!(matches!(server.join().unwrap(), Err(ServerError::Left)));
}

#[cfg(unix)]
#[rstest]
fn a_link_and_its_file_can_both_be_open(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let editor = Editor::on(&fabric);
    let text = fabric.fill(&format!("{HEAD}{WRONG}"));
    fs::write(editor.path("main.fasmpp"), &text).unwrap();
    symlink(editor.path("main.fasmpp"), editor.path("link.fasmpp")).unwrap();
    for name in ["main.fasmpp", "link.fasmpp"] {
        editor.open(name, 1, &text);
        assert_eq!(
            codes(&editor.diagnostics(name, Some(1))),
            ["unknown-option"]
        );
    }
    editor.close("main.fasmpp");
    editor.change("link.fasmpp", 2, json!([{ "text": fabric.fill(HEAD) }]));
    assert!(editor.diagnostics("link.fasmpp", Some(2)).is_empty());
    editor.stop();
}
