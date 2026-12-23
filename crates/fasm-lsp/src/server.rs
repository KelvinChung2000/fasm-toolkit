use crate::files::{Document, Documents, is_program, new_path};
use crate::highlight::{highlight, options};
use crate::look_up::Place;
use crate::text::{Difference, Encoding, Text};
use crate::tree::Tree;
use crate::worker::{Checker, Event, Loader};
use crossbeam_channel::{Sender, select_biased, unbounded};
use fasm::FileId;
use fasm::language::parse_program;
use fasm_device::Device;
use ls_types::notification::{
    Cancel, DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, Exit, LogMessage,
    Notification as _, PublishDiagnostics,
};
use ls_types::request::{
    Completion, Formatting, GotoDefinition, HoverRequest, Request as _, SemanticTokensFullRequest,
};
use ls_types::{
    CancelParams, CompletionOptions, DidChangeTextDocumentParams, DidCloseTextDocumentParams,
    DidOpenTextDocumentParams, DocumentFormattingParams, HoverProviderCapability, InitializeParams,
    InitializeResult, LogMessageParams, MessageType, NumberOrString, OneOf, PositionEncodingKind,
    SemanticTokensParams, ServerCapabilities, ServerInfo, TextDocumentPositionParams,
    TextDocumentSyncCapability, TextDocumentSyncKind, TextDocumentSyncOptions, TextEdit, Uri,
    error_codes,
};
use lsp_server::{
    Connection, ErrorCode, Message, Notification, ProtocolError, Request, RequestId, Response,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{io, mem, thread};
use thiserror::Error;

/// Why the server stopped before the editor told it to.
#[derive(Debug, Error)]
pub enum ServerError {
    #[error("the editor broke the protocol: {0}. Report it to the author of the editor's plugin")]
    Protocol(#[from] ProtocolError),
    #[error(
        "a message of the editor has a fault: {0}. Report it to the author of the editor's plugin"
    )]
    Message(#[from] serde_json::Error),
    #[error(
        "the editor changed `{}`, which is not open. Report it to the author of the editor's \
         plugin",
        .uri.as_str()
    )]
    NotOpen { uri: Uri },
    #[error("the editor left without a `shutdown` request. Start the server again")]
    Left,
    #[error("the check of a design failed. Report the message before this one, and start again")]
    Failed,
    #[error("a message cannot be read or written: {0}. Start the server again")]
    Io(#[from] io::Error),
}

/// What a thread of its own found in the text of a file.
struct Answer {
    id: RequestId,
    path: PathBuf,
    text: Text,
    result: serde_json::Result<serde_json::Value>,
}

struct Server<'c> {
    client: &'c Sender<Message>,
    device: Option<Arc<Device>>,
    encoding: Encoding,
    open: Documents,
    paths: HashMap<Uri, PathBuf>,
    /// The last design that was read from each open file, or `None` if none was.
    trees: HashMap<PathBuf, Option<Arc<Tree>>>,
    /// Requests about files that are not read yet.
    waiting: Vec<(PathBuf, Request)>,
    jobs: Sender<Documents>,
    answers: Sender<Answer>,
}

/// The one edit that gives `text` the form that `format` writes, unless it has that form or has
/// a fault.
fn format(text: &Text, encoding: Encoding) -> Option<TextEdit> {
    let new = match is_program(text.as_ref()) {
        true => parse_program(text.as_ref(), FileId::MAIN).ok()?.to_string(),
        false => fasm::parse_design(text.as_ref()).ok()?.to_string(),
    };
    let difference = Difference::between(text.as_ref(), &new);
    (!difference.is_empty()).then(|| TextEdit {
        range: text.range(&difference.old, encoding),
        new_text: new[difference.new].to_owned(),
    })
}

impl Server<'_> {
    fn send(&self, message: impl Into<Message>) -> Result<(), ServerError> {
        self.client
            .send(message.into())
            .map_err(|_| ServerError::Left)
    }

    fn refuse(&self, id: RequestId, code: i32, message: String) -> Result<(), ServerError> {
        self.send(Response::new_err(id, code, message))
    }

    /// Gives the open documents to the loader after a change.
    fn check(&self) -> Result<(), ServerError> {
        let open = self.open.clone();
        self.jobs.send(open).map_err(|_| ServerError::Failed)
    }

    fn notification(&mut self, message: Notification) -> Result<(), ServerError> {
        match message.method.as_str() {
            DidOpenTextDocument::METHOD => {
                let DidOpenTextDocumentParams { text_document: new } =
                    serde_json::from_value(message.params)?;
                let path = new_path(&new.uri, &self.open);
                let document = Document {
                    uri: new.uri.clone(),
                    version: new.version,
                    text: Text::new(new.text),
                };
                self.paths.insert(new.uri, path.clone());
                self.open.insert(path, document);
                self.check()
            }
            DidChangeTextDocument::METHOD => {
                let DidChangeTextDocumentParams {
                    text_document: new,
                    content_changes,
                } = serde_json::from_value(message.params)?;
                let path = self.paths.get(&new.uri);
                let Some(document) = path.and_then(|path| self.open.get_mut(path)) else {
                    return Err(ServerError::NotOpen { uri: new.uri });
                };
                document.version = new.version;
                for change in content_changes {
                    document.text.apply(change, self.encoding);
                }
                self.check()
            }
            DidCloseTextDocument::METHOD => {
                let DidCloseTextDocumentParams { text_document: old } =
                    serde_json::from_value(message.params)?;
                let Some(path) = self.paths.remove(&old.uri) else {
                    return Err(ServerError::NotOpen { uri: old.uri });
                };
                self.open.remove(&path);
                self.trees.remove(&path);
                self.answer_waiting(&path)?;
                self.check()
            }
            Cancel::METHOD => {
                let CancelParams { id } = serde_json::from_value(message.params)?;
                let id = match id {
                    NumberOrString::Number(id) => RequestId::from(id),
                    NumberOrString::String(id) => RequestId::from(id),
                };
                let mut cancelled = self.waiting.extract_if(.., |(_, request)| request.id == id);
                if let Some((_, Request { id, .. })) = cancelled.next() {
                    drop(cancelled);
                    let text = "the editor cancelled the request".to_owned();
                    self.refuse(id, error_codes::REQUEST_CANCELLED as i32, text)?;
                }
                Ok(())
            }
            Exit::METHOD => Err(ServerError::Left),
            _ => Ok(()),
        }
    }

    fn request(&mut self, request: Request) -> Result<(), ServerError> {
        let uri = match request.method.as_str() {
            Formatting::METHOD => {
                serde_json::from_value::<DocumentFormattingParams>(request.params.clone())
                    .map(|params| params.text_document.uri)
            }
            SemanticTokensFullRequest::METHOD => {
                serde_json::from_value::<SemanticTokensParams>(request.params.clone())
                    .map(|params| params.text_document.uri)
            }
            GotoDefinition::METHOD | HoverRequest::METHOD | Completion::METHOD => {
                serde_json::from_value::<TextDocumentPositionParams>(request.params.clone())
                    .map(|params| params.text_document.uri)
            }
            method => {
                let text = format!("the server has no `{method}`. Read its capabilities");
                return self.refuse(request.id, ErrorCode::MethodNotFound as i32, text);
            }
        };
        let uri = match uri {
            Ok(uri) => uri,
            Err(error) => {
                let text =
                    format!("a parameter has a fault: {error}. Send it as the protocol says");
                return self.refuse(request.id, ErrorCode::InvalidParams as i32, text);
            }
        };
        let Some(path) = self.paths.get(&uri).cloned() else {
            let text = format!("`{}` is not open. Open it first", uri.as_str());
            return self.refuse(request.id, ErrorCode::InvalidParams as i32, text);
        };
        let encoding = self.encoding;
        match request.method.as_str() {
            Formatting::METHOD => self.find(request.id, &path, move |text| {
                serde_json::to_value(Vec::from_iter(format(text, encoding)))
            }),
            SemanticTokensFullRequest::METHOD => {
                let device = self.device.clone();
                self.find(request.id, &path, move |text| {
                    serde_json::to_value(highlight(text, encoding, device.as_deref()))
                });
            }
            _ => {
                self.waiting.push((path.clone(), request));
                self.answer_waiting(&path)?;
            }
        }
        Ok(())
    }

    /// Answers with what `find` makes of the text, in a thread that nothing waits for.
    fn find(
        &self,
        id: RequestId,
        path: &Path,
        find: impl FnOnce(&Text) -> serde_json::Result<serde_json::Value> + Send + 'static,
    ) {
        let (path, text) = (path.to_owned(), self.open[path].text.clone());
        let answers = self.answers.clone();
        thread::spawn(move || {
            let result = find(&text);
            let answer = Answer {
                id,
                path,
                text,
                result,
            };
            answers.send(answer)
        });
    }

    /// The answer does not fit a text that changed in the meantime.
    fn found(&self, answer: Answer) -> Result<(), ServerError> {
        let open = self.open.get(&answer.path);
        if open.is_some_and(|open| open.text.is(&answer.text)) {
            return self.send(Response {
                id: answer.id,
                response_result: Ok(answer.result?),
            });
        }
        let text = "the text changed. Ask again".to_owned();
        self.refuse(answer.id, error_codes::CONTENT_MODIFIED as i32, text)
    }

    /// Answers the requests about the file at `path`, unless it is open and not read yet.
    fn answer_waiting(&mut self, path: &Path) -> Result<(), ServerError> {
        if self.open.contains_key(path) && !self.trees.contains_key(path) {
            return Ok(());
        }
        let ready: Vec<_> = (self.waiting)
            .extract_if(.., |(waiting, _)| waiting == path)
            .collect();
        for (_, Request { id, method, params }) in ready {
            let params = serde_json::from_value(params)?;
            self.look_up(path, id, method, params)?;
        }
        Ok(())
    }

    fn look_up(
        &self,
        path: &Path,
        id: RequestId,
        method: String,
        params: TextDocumentPositionParams,
    ) -> Result<(), ServerError> {
        let Some(document) = self.open.get(path) else {
            return self.send(Response::new_ok(id, serde_json::Value::Null));
        };
        let place = Place {
            text: document.text.clone(),
            position: params.position,
            encoding: self.encoding,
            tree: self.trees.get(path).cloned().flatten(),
            path: path.to_owned(),
            open: self.open.clone(),
        };
        let device = self.device.clone();
        self.find(id, path, move |_| {
            let device = device.as_deref();
            match method.as_str() {
                GotoDefinition::METHOD => serde_json::to_value(place.definition(device)),
                HoverRequest::METHOD => {
                    serde_json::to_value(device.and_then(|device| place.hover(device)))
                }
                _ => serde_json::to_value(device.and_then(|device| place.completions(device))),
            }
        });
        Ok(())
    }

    fn event(&mut self, event: Event) -> Result<(), ServerError> {
        match event {
            Event::Faults(params) => self.send(Notification::new(
                PublishDiagnostics::METHOD.to_owned(),
                params,
            )),
            Event::Loaded { path, .. } if !self.open.contains_key(&path) => Ok(()),
            Event::Loaded { path, tree } => {
                let known = self.trees.entry(path.clone()).or_default();
                if tree.is_some() {
                    let old = mem::replace(known, tree);
                    thread::spawn(move || drop(old));
                }
                self.answer_waiting(&path)
            }
        }
    }
}

fn capabilities(encoding: Encoding, has_device: bool) -> ServerCapabilities {
    let sync = TextDocumentSyncOptions {
        open_close: Some(true),
        change: Some(TextDocumentSyncKind::INCREMENTAL),
        ..TextDocumentSyncOptions::default()
    };
    let triggers = [" ", "\"", ".", "/", ":", "(", "[", "<", ","]
        .map(str::to_owned)
        .to_vec();
    ServerCapabilities {
        position_encoding: Some(encoding.kind()),
        text_document_sync: Some(TextDocumentSyncCapability::Options(sync)),
        definition_provider: Some(OneOf::Left(true)),
        document_formatting_provider: Some(OneOf::Left(true)),
        semantic_tokens_provider: Some(options().into()),
        hover_provider: has_device.then_some(HoverProviderCapability::Simple(true)),
        completion_provider: has_device.then(|| CompletionOptions {
            trigger_characters: Some(triggers),
            ..CompletionOptions::default()
        }),
        ..ServerCapabilities::default()
    }
}

/// Serves the editor at the other end of `connection` until it tells the server to stop.
/// Without a `device`, there is no check of a design that can be read, no hover and no completion.
pub fn run(connection: &Connection, device: Option<Arc<Device>>) -> Result<(), ServerError> {
    let (id, params) = connection.initialize_start()?;
    let params: InitializeParams = serde_json::from_value(params)?;
    let known = params.capabilities.general;
    let known = known.and_then(|general| general.position_encodings);
    let encoding = match known.is_some_and(|known| known.contains(&PositionEncodingKind::UTF8)) {
        true => Encoding::Utf8,
        false => Encoding::Utf16,
    };
    let result = InitializeResult {
        capabilities: capabilities(encoding, device.is_some()),
        server_info: Some(ServerInfo {
            name: "fasm-toolkit".to_owned(),
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        }),
        ..InitializeResult::default()
    };
    connection.initialize_finish(id, serde_json::to_value(result)?)?;
    let (jobs, all_jobs) = unbounded();
    let (loaded, all_loaded) = unbounded();
    let (found, events) = unbounded();
    let (answers, all_answers) = unbounded();
    let loader = Loader {
        encoding,
        jobs: all_jobs,
        events: found.clone(),
        loaded,
    };
    thread::spawn(move || loader.run());
    let checker = Checker {
        device: device.clone(),
        encoding,
        jobs: all_loaded,
        events: found,
    };
    thread::spawn(move || checker.run());
    let mut server = Server {
        client: &connection.sender,
        device,
        encoding,
        open: Documents::new(),
        paths: HashMap::new(),
        trees: HashMap::new(),
        waiting: Vec::new(),
        jobs,
        answers,
    };
    if server.device.is_none() {
        let message = "No chip database is open, so designs are not checked against a device. \
                       Start the server with `--chipdb FILE` to do so";
        let params = LogMessageParams {
            typ: MessageType::INFO,
            message: message.to_owned(),
        };
        server.send(Notification::new(LogMessage::METHOD.to_owned(), params))?;
    }
    loop {
        select_biased! {
            recv(connection.receiver) -> message => match message.map_err(|_| ServerError::Left)? {
                Message::Request(request) if connection.handle_shutdown(&request)? => return Ok(()),
                Message::Request(request) => server.request(request)?,
                Message::Notification(message) => server.notification(message)?,
                Message::Response(_) => {}
            },
            recv(events) -> event => server.event(event.map_err(|_| ServerError::Failed)?)?,
            recv(all_answers) -> answer => {
                server.found(answer.expect("the server has a sender"))?;
            }
        }
    }
}

/// Serves an editor over the standard input and output, which nothing else may use.
pub fn serve(device: Option<Arc<Device>>) -> Result<(), ServerError> {
    let (connection, threads) = Connection::stdio();
    run(&connection, device)?;
    drop(connection);
    Ok(threads.join()?)
}
