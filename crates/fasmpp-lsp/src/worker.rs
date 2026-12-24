use crate::faults::{Client, Found};
use crate::files::{Documents, Reader, Reads, Source, uri};
use crate::text::Encoding;
use crate::tree::Tree;
use crossbeam_channel::{Receiver, Sender};
use fasmpp::{LoadFault, load_source_from};
use himbaechel_device::Device;
use ls_types::{Diagnostic, PublishDiagnosticsParams, Uri};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

pub(crate) enum Event {
    /// The file at `path` was read. There is no `tree` if it has a fault.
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
    /// Empty until the design is checked against the device.
    faults: OnceLock<Vec<Found>>,
}

type Roots = BTreeMap<PathBuf, Arc<Root>>;

/// The designs that no other one includes, because that one has their faults too.
fn shown(roots: &Roots) -> impl Iterator<Item = &Root> {
    (roots.iter())
        .filter(|(path, _)| !roots.values().any(|root| root.includes(path)))
        .map(|(_, root)| root.as_ref())
}

/// The open files and their designs, for the check against the device.
pub(crate) struct Loaded {
    open: Documents,
    roots: Roots,
}

impl Root {
    fn load(path: &Path, client: Client<'_>) -> Self {
        let mut reader = Reader::new(client.open);
        let loaded = load_source_from(path, &mut reader);
        let faults = match &loaded {
            Ok(_) => OnceLock::new(),
            Err(error) => vec![client.load_fault(&reader, error)].into(),
        };
        let is_missing_file =
            matches!(&loaded, Err(error) if matches!(error.fault, LoadFault::Read(_)));
        let Reader { reads, sources, .. } = reader;
        let tree = loaded.map(|syntax| Tree::new(syntax, path, sources).into());
        Self {
            reads,
            tree: tree.ok(),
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
            let mut included = tree.sources().skip(1);
            included.any(|Source { path: file, .. }| file == path)
        })
    }

    fn check(&self, device: Option<&Device>, client: Client<'_>) {
        if let Some(tree) = &self.tree {
            self.faults.get_or_init(|| {
                let found = device.map_or_else(Vec::new, |device| tree.diagnose(device));
                let found = found.iter().map(|found| client.design_fault(tree, found));
                found.collect()
            });
        }
    }
}

/// Reads the newest documents, which takes a short time.
pub(crate) struct Loader {
    pub(crate) encoding: Encoding,
    pub(crate) jobs: Receiver<Documents>,
    pub(crate) events: Sender<Event>,
    pub(crate) loaded: Sender<Loaded>,
}

/// The other end of a channel is gone, so the server stops.
pub(crate) struct Stopped;

impl Loader {
    pub(crate) fn run(self) -> Result<(), Stopped> {
        let mut roots = Roots::new();
        while let Ok(first) = self.jobs.recv() {
            let open = self.jobs.try_iter().last().unwrap_or(first);
            self.load(&open, &mut roots)?;
            let roots = roots.clone();
            self.loaded
                .send(Loaded { open, roots })
                .map_err(|_| Stopped)?;
        }
        Ok(())
    }

    fn load(&self, open: &Documents, roots: &mut Roots) -> Result<(), Stopped> {
        let encoding = self.encoding;
        roots.retain(|path, root| open.contains_key(path) && root.is_current(open));
        for path in open.keys() {
            if !roots.contains_key(path) {
                let root = Root::load(path, Client { open, encoding });
                let (path, tree) = (path.clone(), root.tree.clone());
                roots.insert(path.clone(), root.into());
                let event = Event::Loaded { path, tree };
                self.events.send(event).map_err(|_| Stopped)?;
            }
        }
        Ok(())
    }
}

struct Published {
    uri: Uri,
    version: Option<i32>,
    diagnostics: Vec<Diagnostic>,
}

/// Checks the newest designs against the device, which can take seconds.
pub(crate) struct Checker {
    pub(crate) device: Option<Arc<Device>>,
    pub(crate) encoding: Encoding,
    pub(crate) jobs: Receiver<Loaded>,
    pub(crate) events: Sender<Event>,
}

impl Checker {
    /// Stops the work on older designs between two of them.
    pub(crate) fn run(self) -> Result<(), Stopped> {
        let mut published = BTreeMap::new();
        while let Ok(first) = self.jobs.recv() {
            let Loaded { open, roots } = self.jobs.try_iter().last().unwrap_or(first);
            if self.check(&open, &roots) {
                self.publish(&open, &roots, &mut published)?;
            }
        }
        Ok(())
    }

    /// Whether every design is checked. It is not if there are newer documents.
    fn check(&self, open: &Documents, roots: &Roots) -> bool {
        let encoding = self.encoding;
        for root in shown(roots) {
            if !self.jobs.is_empty() {
                return false;
            }
            root.check(self.device.as_deref(), Client { open, encoding });
        }
        self.jobs.is_empty()
    }

    /// Sends the diagnostics of each file whose text or diagnostics changed.
    fn publish(
        &self,
        open: &Documents,
        roots: &Roots,
        published: &mut BTreeMap<PathBuf, Published>,
    ) -> Result<(), Stopped> {
        let mut found: BTreeMap<_, Vec<Diagnostic>> =
            open.keys().map(|path| (path, Vec::new())).collect();
        for root in shown(roots) {
            let mut own: BTreeMap<_, Vec<Diagnostic>> = BTreeMap::new();
            for (file, diagnostic) in root.faults.get().into_iter().flatten() {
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
            self.send(PublishDiagnosticsParams::new(uri, Vec::new(), None))?;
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
                self.send(params)?;
                published.insert(path.clone(), new);
            }
        }
        Ok(())
    }

    fn send(&self, faults: PublishDiagnosticsParams) -> Result<(), Stopped> {
        self.events.send(Event::Faults(faults)).map_err(|_| Stopped)
    }
}
