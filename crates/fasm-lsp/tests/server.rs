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
use common::names::{CELL, COLUMN, Names, ROW, SOURCE_FIRST, TWO_TILE, anchored, mix, net};

const HEAD: &str = "fasmpp 2\ndesign \"d\" part \"PART\"\n";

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
#[case::syntax(format!("{HEAD}net \"n\" {{\n  §rout \"a\" Z§\n}}\n"), "syntax", 1)]
#[case::text(format!("{HEAD}§TILE.CLOCK[1:3]§\n"), "invalid-text", 1)]
#[case::first_line_of_a_block(HEAD.to_owned() + "§inst \"mix\" PAD at MIX_SITE {§\n}\n", "wrong-site-type", 1)]
#[case::header("fasmpp 2\n§design \"d\" part \"other\"§\n".to_owned(), "wrong-part", 1)]
#[case::statement(HEAD.to_owned() + &mix("§attr CLOCK = BLUE§ # é"), "unknown-option", 1)]
#[case::missing_file(format!("{HEAD}§include \"none.fasmpp\"§\n"), "load", 1)]
#[case::file_that_includes_itself(format!("{HEAD}§include \"main.fasmpp\"§\n"), "load", 1)]
#[case::gap(HEAD.to_owned() + &net("§route \"pad\" Z ~> TILE MEET§"), "open-gap", 3)]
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
    let text = fabric.fill(&format!("{HEAD}{}", mix("attr CLOCK = BLUE")));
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
#[case::with_a_prefix(" as \"lib\"")]
fn a_fault_of_an_included_file_is_in_that_file(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] prefix: &str,
    #[values(false, true)] is_open: bool,
) {
    let editor = Editor::on(&fabric);
    let (library, range) = range(&fabric.fill(&format!("{HEAD}{}", mix("§attr CLOCK = BLUE§"))));
    fs::write(editor.path("lib.fasmpp"), library).unwrap();
    if is_open {
        editor.open("lib.fasmpp", 1, &fabric.fill(HEAD));
        assert!(editor.diagnostics("lib.fasmpp", Some(1)).is_empty());
    }
    let main = fabric.fill(&format!("{HEAD}include \"lib.fasmpp\"{prefix}\n"));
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
    let library = fabric.fill(&format!("{HEAD}{}", mix("attr CLOCK = BLUE")));
    fs::write(editor.path("lib.fasmpp"), library).unwrap();
    for name in ["a.fasmpp", "b.fasmpp"] {
        editor.open(
            name,
            1,
            &fabric.fill(&format!("{HEAD}include \"lib.fasmpp\"\n")),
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
fn a_fault_of_a_copy_is_in_the_macro_and_names_the_copy(#[values(COLUMN, ROW)] fabric: Names) {
    let cell = anchored("inst \"b\" PAD at PAD1 {\n§attr CLOCK = BLUE§\n}");
    let place = "place \"m\" as \"u\" at MIX2";
    let (text, fault) = range(&fabric.fill(&format!("{HEAD}{cell}{place}\n")));
    let (_, copy) = range(&fabric.fill(&format!("{HEAD}{}§{place}§\n", cell.replace('§', ""))));
    let editor = Editor::on(&fabric);
    editor.open("main.fasmpp", 1, &text);
    let found = editor.diagnostics("main.fasmpp", Some(1));
    assert_eq!(codes(&found), ["unknown-option"]);
    let related = &found[0]["relatedInformation"][0]["location"];
    assert_eq!(found[0]["range"], fault);
    assert_eq!(
        related,
        &json!({ "uri": editor.uri("main.fasmpp"), "range": copy })
    );
    editor.stop();
}

const TOP: &str = "\
include \"lib.fasmpp\" as \"cpu\"
macro \"cell\" anchor \"mix\" {
  inst \"mix\" MIX at MIX1 {
  }
  inst \"pad\" PAD at PAD1 {
  }
  net \"ci\" port \"ci\" at \"mix\" I0 {
  }
  net \"one\" vcc port \"co\" at \"pad\" D {
  }
}
place \"cell\" as \"u\" at MIX2, MIX3
inst \"pad\" PAD at PAD4 {
}
net \"n\" {
  outpin \"pad\" Z
  route \"pad\" Z ~> port \"u[0]\" \"ci\" ~> port \"cpu/v\" \"a\"
}
chain \"u\" co -> ci
";

const LIBRARY: &str = "\
macro \"cell\" anchor \"b\" {
  inst \"b\" MIX at MIX1 {
  }
  net \"a\" port \"a\" at \"b\" I0 {
  }
}
place \"cell\" as \"v\" at MIX4
";

/// `use_of` and `definition` are parts of a file with a `§` in the word.
#[rstest]
#[case::include_path("include \"l§ib", "lib.fasmpp", "fasmpp 2")]
#[case::anchor("anchor \"§mix", "main.fasmpp", "inst §\"mix\"§")]
#[case::instance_in_a_macro("at \"mi§x\" I0", "main.fasmpp", "inst §\"mix\"§")]
#[case::instance("outpin \"§pad", "main.fasmpp", "inst §\"pad\"§ PAD at PAD4")]
#[case::own_name("net \"§n\"", "main.fasmpp", "net §\"n\"§")]
#[case::macro_name("place \"ce§ll", "main.fasmpp", "macro §\"cell\"§ anchor \"mix\"")]
#[case::copy_of_an_array("port \"u§[0]", "main.fasmpp", "as §\"u\"§")]
#[case::array("chain \"§u", "main.fasmpp", "as §\"u\"§")]
#[case::port("\"c§i\" ~>", "main.fasmpp", "port §\"ci\"§")]
#[case::port_of_a_chain("c§o ->", "main.fasmpp", "port §\"co\"§")]
#[case::copy_in_an_included_file("\"cpu§/v\"", "lib.fasmpp", "as §\"v\"§")]
#[case::port_in_an_included_file("\"§a\"\n", "lib.fasmpp", "port §\"a\"§")]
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

#[rstest]
fn a_definition_moves_with_the_text(#[values(TWO_TILE, SOURCE_FIRST)] fabric: Names) {
    let mut editor = Editor::on(&fabric);
    let (before, marked) = (mix(""), net("outpin \"p§ad\" Z"));
    let (text, _) = cursor(&fabric.fill(&format!("{HEAD}{before}{marked}")));
    editor.open("main.fasmpp", 1, &text);
    editor.diagnostics("main.fasmpp", Some(1));
    let (text, position) = cursor(&fabric.fill(&format!("{HEAD}inst \"\n{before}{marked}")));
    editor.change("main.fasmpp", 2, json!([{ "text": text }]));
    let document = json!({ "uri": editor.uri("main.fasmpp") });
    let params = json!({ "textDocument": document, "position": position });
    let found = editor.ask("textDocument/definition", params).unwrap();
    let (_, expected) = range(&text.replacen("\"pad\"", "§\"pad\"§", 1));
    assert_eq!(found["range"], expected);
    editor.stop();
}

#[rstest]
#[case::site(mix("").replace("MIX_SITE", "§MIX_§SITE"), "Site `MIX_SITE` of type `MIX`, in tile `TILE` of type `KIND`")]
#[case::options(mix("attr §CLOCK = RISING"), "Setting `CLOCK`: `RISING`, `FALLING`")]
#[case::number(mix("attr TABLE = §8'h2D"), "Setting `TABLE`: a number of 8 bits")]
#[case::annotation(
    mix("attr CLOCK = RISING { cell = §\"u/ff\" }"),
    "Setting `CLOCK`: `RISING`, `FALLING`"
)]
#[case::pip(
    net("outpin \"pad\" Z\npip TILE TWIN0 -> §MEET"),
    "PIP `TILE TWIN0 -> MEET`\n\n```fasm\nTILE.TWIN0>MEET\n```"
)]
#[case::hop(
    net("route \"pad\" Z -> TILE TWIN0 -> §TWIN1 -> TAP"),
    "No PIP, because this step is on the node of the one before it"
)]
#[case::hop_with_a_pip(
    net("route \"pad\" Z -> TILE TWIN0 -> TWIN1 -> T§AP"),
    "PIP `TILE TWIN0 -> TAP`\n\n```fasm\nTILE.TWIN0>TAP\n```"
)]
#[case::permanent_pip(
    net("route \"pad\" Z -> TILE §TWIN0 -> TAP"),
    "PIP `TILE PAD_OUT -> TWIN0` has no features, because it is a permanent connection"
)]
fn hover_tells_what_the_device_has(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] marked: String,
    #[case] expected: &str,
) {
    let marked = marked.replace("§MIX_§SITE", "§MIX_SITE");
    let mut editor = Editor::on(&fabric);
    let marked = fabric.fill(&format!("{HEAD}{marked}"));
    let found = editor.ask_at("main.fasmpp", &marked, "textDocument/hover");
    assert_eq!(found["contents"]["value"], fabric.fill(expected));
    editor.stop();
}

/// The texts do not parse, so the names come from the text before the last change.
#[rstest]
#[case::site("inst \"x\" MIX at X0§\n", &["MIX_SITE"])]
#[case::site_of_another_type("inst \"x\" PAD at X0§\n", &["PAD_SITE"])]
#[case::setting("inst \"x\" MIX at MIX_SITE {\n  attr §\n", &["CLOCK", "TABLE", "LEVEL"])]
#[case::setting_value("inst \"x\" MIX at MIX_SITE {\n  attr LEVEL = §\n", &["\"1.0\"", "\"1.8\""])]
#[case::no_value_for_a_number("inst \"x\" MIX at MIX_SITE {\n  attr TABLE = §\n", &[])]
#[case::setting_outside_an_instance("inst \"x\" MIX at MIX_SITE {\n}\n  attr §\n", &[])]
#[case::pin("net \"m\" {\n  outpin \"pad\" §\n", &["D", "Z"])]
#[case::step("net \"m\" {\n  route \"pad\" Z -> TILE TWIN0 -> §\n", &["MEET", "TAP", "\"pad\" D", "\"mix\" I"])]
#[case::inside_a_comment("# route \"pad\" §\n", &[])]
fn completion_offers_what_fits(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] marked: &str,
    #[case] expected: &[&str],
) {
    let mut editor = Editor::on(&fabric);
    let before = fabric.fill(&format!("{HEAD}{}{}", mix(""), net("")));
    editor.open("main.fasmpp", 1, &before);
    editor.diagnostics("main.fasmpp", Some(1));
    let (text, position) = cursor(&format!("{before}{}", fabric.fill(marked)));
    editor.change("main.fasmpp", 2, json!([{ "text": text }]));
    let document = json!({ "uri": editor.uri("main.fasmpp") });
    let params = json!({ "textDocument": document, "position": position });
    let found = editor.ask("textDocument/completion", params).unwrap();
    let items = found["items"].as_array().map_or(&[][..], Vec::as_slice);
    let labels: Vec<_> = items
        .iter()
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    let expected: Vec<_> = expected.iter().map(|name| fabric.fill(name)).collect();
    assert_eq!(labels, expected);
    editor.stop();
}

#[rstest]
fn a_copy_gets_the_sites_of_its_anchor(#[values(COLUMN, ROW)] fabric: Names) {
    let mut editor = Editor::on(&fabric);
    let before = fabric.fill(&format!("{HEAD}{CELL}"));
    editor.open("main.fasmpp", 1, &before);
    editor.diagnostics("main.fasmpp", Some(1));
    let marked = "place \"cell\" as \"u\" at MIX1, §\n";
    let (text, position) = cursor(&format!("{before}{}", fabric.fill(marked)));
    editor.change("main.fasmpp", 2, json!([{ "text": text }]));
    let document = json!({ "uri": editor.uri("main.fasmpp") });
    let params = json!({ "textDocument": document, "position": position });
    let found = editor.ask("textDocument/completion", params).unwrap();
    let labels: Vec<_> = (found["items"].as_array().unwrap().iter())
        .map(|item| item["label"].as_str().unwrap())
        .collect();
    let expected = fabric.fill("MIX0 MIX1 MIX2 MIX3 MIX4");
    assert_eq!(labels, expected.split(' ').collect::<Vec<_>>());
    editor.stop();
}

#[rstest]
#[case::other_spaces("inst \"mix\"   MIX at MIX_SITE {\n    CLOCK.RISING # é\n}\n")]
#[case::already_formatted("inst \"mix\" MIX at MIX_SITE {\n}\n")]
#[case::syntax_fault("inst   \"mix\"\n")]
fn format_gives_the_text_of_the_writer(
    #[values(TWO_TILE, SOURCE_FIRST)] fabric: Names,
    #[case] statements: &str,
) {
    let mut editor = Editor::on(&fabric);
    let text = fabric.fill(&format!("{HEAD}{statements}"));
    let expected = match fasm::parse_design(&text) {
        Ok(design) => design.to_string(),
        Err(_) => text.clone(),
    };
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

/// Each token as its line, its column, its length and its type.
fn highlighted(editor: &mut Editor, name: &str) -> Vec<(u64, u64, u64, String)> {
    let params = json!({ "textDocument": { "uri": editor.uri(name) } });
    let found = editor.ask("textDocument/semanticTokens/full", params);
    let types = &editor.capabilities["semanticTokensProvider"]["legend"]["tokenTypes"];
    let numbers: Vec<u64> = serde_json::from_value(found.unwrap()["data"].take()).unwrap();
    let (mut line, mut column) = (0, 0);
    let tokens = numbers.chunks(5).map(|token| {
        column = if token[0] == 0 { column } else { 0 } + token[1];
        line += token[0];
        let kind = types[token[3] as usize].as_str().unwrap().to_owned();
        (line, column, token[2], kind)
    });
    tokens.collect()
}

#[rstest]
#[case::utf_16(
    &["utf-16"],
    "A.B # é😀\ninst \"é😀\" MIX\n",
    &[(0, 0, 3, "property"), (0, 4, 5, "comment"), (1, 0, 4, "keyword"), (1, 5, 5, "string"), (1, 11, 3, "type")]
)]
#[case::utf_8(
    &["utf-8"],
    "A.B # é😀\ninst \"é😀\" MIX\n",
    &[(0, 0, 3, "property"), (0, 4, 8, "comment"), (1, 0, 4, "keyword"), (1, 5, 8, "string"), (1, 14, 3, "type")]
)]
#[case::syntax_fault(
    &["utf-16"],
    "fasmpp 2\nroute T W -> ->\n\n  attr A = B",
    &[
        (0, 0, 6, "keyword"),
        (0, 7, 1, "number"),
        (1, 0, 5, "keyword"),
        (1, 6, 1, "namespace"),
        (1, 8, 1, "function"),
        (1, 10, 2, "operator"),
        (1, 13, 2, "operator"),
        (3, 2, 4, "keyword"),
        (3, 7, 1, "property"),
        (3, 9, 1, "operator"),
        (3, 11, 1, "enumMember"),
    ]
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
    editor.open("fault.fasmpp", 1, "fasmpp 2\nnet\n");
    assert_eq!(
        codes(&editor.diagnostics("fault.fasmpp", Some(1))),
        ["syntax"]
    );
    let marked = fabric.fill(&format!(
        "{HEAD}{}{}",
        mix("attr NONE = 1"),
        net("outpin \"§mix\" O")
    ));
    let found = editor.ask_at("main.fasmpp", &marked, "textDocument/definition");
    assert_eq!(
        found["range"]["start"],
        json!({ "line": 2, "character": 5 })
    );
    assert!(editor.diagnostics("main.fasmpp", Some(1)).is_empty());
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
    let text = fabric.fill(&format!("{HEAD}{}", mix("attr CLOCK = BLUE")));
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
