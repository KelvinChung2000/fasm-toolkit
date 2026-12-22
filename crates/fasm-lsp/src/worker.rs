use crate::faults::{Client, Found};
use crate::files::{Documents, Reader, Reads, Source, uri};
use crate::text::Encoding;
use crate::tree::Tree;
use crossbeam_channel::{Receiver, SendError, Sender};
use fasm::LoadFault;
use fasm_device::{Device, diagnose};
use ls_types::{Diagnostic, PublishDiagnosticsParams, Uri};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) enum Event {
    /// The design at `path` was read. There is no `tree` if it has a fault.
    Loaded {
        path: PathBuf,
        tree: Option<Arc<Tree>>,
    },
    Faults(PublishDiagnosticsParams),
}

/// The design of one open file.
struct Root {
    reads: Reads,
    tree: Option<Arc<Tree>>,
    /// Whether a file was missing, which can come at any time.
    is_missing_file: bool,
    /// `None` until the design is checked against the device.
    faults: Option<Vec<Found>>,
}

impl Root {
    fn load(path: &Path, client: Client<'_>) -> Self {
        let mut reader = Reader::new(client.open);
        let loaded = reader.load(path);
        let faults = match &loaded {
            Ok(_) => None,
            Err(error) => Some(vec![client.load_fault(&reader, error)]),
        };
        let is_missing_file =
            matches!(&loaded, Err(error) if matches!(error.fault, LoadFault::Read(_)));
        let Reader { reads, sources, .. } = reader;
        let tree = loaded.ok().map(|design| Tree::new(design, sources).into());
        Self {
            reads,
            tree,
            is_missing_file,
            faults,
        }
    }

    fn is_current(&self, open: &Documents) -> bool {
        let is_same = |(path, read): (&PathBuf, &Option<_>)| match (read, open.get(path)) {
            (Some(read), Some(document)) => document.text.is(read),
            (None, None) => true,
            _ => false,
        };
        !self.is_missing_file && self.reads.iter().all(is_same)
    }

    /// Whether the faults of the file at `path` are also in this design.
    fn includes(&self, path: &Path) -> bool {
        self.tree.as_ref().is_some_and(|tree| {
            let mut included = tree.sources().iter().skip(1);
            included.any(|Source { path: file, .. }| file == path)
        })
    }

    fn check(&mut self, device: Option<&Device>, client: Client<'_>) {
        if let (None, Some(tree)) = (&self.faults, &self.tree) {
            let found = device.map_or_else(Vec::new, |device| diagnose(tree.design(), device));
            let found = found.iter().map(|found| client.design_fault(tree, found));
            self.faults = Some(found.collect());
        }
    }
}

struct Published {
    uri: Uri,
    version: Option<i32>,
    diagnostics: Vec<Diagnostic>,
}

pub(crate) struct Worker {
    pub(crate) device: Option<Arc<Device>>,
    pub(crate) encoding: Encoding,
    pub(crate) jobs: Receiver<Documents>,
    pub(crate) events: Sender<Event>,
}

impl Worker {
    /// Reads and checks the newest documents until there are no more. Stops the work on older
    /// ones between two designs.
    pub(crate) fn run(self) -> Result<(), SendError<Event>> {
        let mut roots = BTreeMap::new();
        let mut published = BTreeMap::new();
        while let Ok(first) = self.jobs.recv() {
            let open = self.jobs.try_iter().last().unwrap_or(first);
            self.load(&open, &mut roots)?;
            if self.check(&open, &mut roots) {
                self.publish(&open, &roots, &mut published)?;
            }
        }
        Ok(())
    }

    fn load(
        &self,
        open: &Documents,
        roots: &mut BTreeMap<PathBuf, Root>,
    ) -> Result<(), SendError<Event>> {
        let encoding = self.encoding;
        roots.retain(|path, root| open.contains_key(path) && root.is_current(open));
        for path in open.keys() {
            if !roots.contains_key(path) {
                let root = Root::load(path, Client { open, encoding });
                let (path, tree) = (path.clone(), root.tree.clone());
                roots.insert(path.clone(), root);
                self.events.send(Event::Loaded { path, tree })?;
            }
        }
        Ok(())
    }

    /// Whether every design is checked. It is not if there are newer documents.
    fn check(&self, open: &Documents, roots: &mut BTreeMap<PathBuf, Root>) -> bool {
        let encoding = self.encoding;
        for path in open.keys() {
            if roots.values().any(|root| root.includes(path)) {
                continue;
            }
            if !self.jobs.is_empty() {
                return false;
            }
            let root = roots.get_mut(path).expect("every open file is loaded");
            root.check(self.device.as_deref(), Client { open, encoding });
        }
        self.jobs.is_empty()
    }

    /// Sends the diagnostics of each file whose text or diagnostics changed.
    fn publish(
        &self,
        open: &Documents,
        roots: &BTreeMap<PathBuf, Root>,
        published: &mut BTreeMap<PathBuf, Published>,
    ) -> Result<(), SendError<Event>> {
        let mut found: BTreeMap<_, Vec<Diagnostic>> =
            open.keys().map(|path| (path, Vec::new())).collect();
        for (path, root) in roots {
            if roots.values().any(|other| other.includes(path)) {
                continue;
            }
            let mut own: BTreeMap<_, Vec<Diagnostic>> = BTreeMap::new();
            for (file, diagnostic) in root.faults.iter().flatten() {
                own.entry(file).or_default().push(diagnostic.clone());
            }
            for (file, mut diagnostics) in own {
                let known = found.entry(file).or_default();
                diagnostics.retain(|diagnostic| !known.contains(diagnostic));
                known.append(&mut diagnostics);
            }
        }
        let gone = published.extract_if(.., |path, _| !found.contains_key(path));
        for (_, Published { uri, .. }) in gone.filter(|(_, gone)| !gone.diagnostics.is_empty()) {
            let none = PublishDiagnosticsParams::new(uri, Vec::new(), None);
            self.events.send(Event::Faults(none))?;
        }
        for (path, diagnostics) in found {
            let new = Published {
                uri: uri(path, open),
                version: open.get(path).map(|document| document.version),
                diagnostics,
            };
            let is_known = published.get(path).is_some_and(|old| {
                old.version == new.version
                    && old.uri == new.uri
                    && old.diagnostics == new.diagnostics
            });
            if !is_known {
                let Published {
                    uri,
                    version,
                    diagnostics,
                } = &new;
                let params =
                    PublishDiagnosticsParams::new(uri.clone(), diagnostics.clone(), *version);
                self.events.send(Event::Faults(params))?;
                published.insert(path.clone(), new);
            }
        }
        Ok(())
    }
}
