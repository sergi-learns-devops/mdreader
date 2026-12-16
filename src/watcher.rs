//! Observador del sistema de ficheros para recargar el documento
//! automáticamente cuando el archivo abierto cambia en disco (live reload).

use notify::{event::ModifyKind, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Tiempo de calma exigido tras el último evento antes de recargar. Evita
/// recargar el documento entero una vez por escritura intermedia cuando un
/// editor guarda en varios pasos o escribe de forma continua.
const DEBOUNCE: Duration = Duration::from_millis(150);

/// Encapsula el watcher de `notify` y el canal por el que llegan los eventos
/// de modificación. Mientras esta estructura viva, el archivo se vigila.
pub struct FileWatcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<()>,
    /// `Instant` del último evento recibido del archivo observado (o `None`
    /// si ya se consumió). Se usa para el tiempo de calma del debounce.
    last_event: Mutex<Option<Instant>>,
}

impl FileWatcher {
    /// Crea un watcher que vigila el `path` indicado.
    ///
    /// Observa el DIRECTORIO contenedor (no el archivo) filtrando los eventos
    /// por la ruta del archivo: los editores que guardan reemplazando el
    /// archivo (write-temp + rename, como vim o `sed -i`) invalidan un watch
    /// sobre el inode viejo, mientras que el watch del directorio sobrevive.
    pub fn new(path: &Path) -> notify::Result<Self> {
        let (tx, rx) = channel();

        // Ruta canónica para comparar contra los eventos del watcher.
        let target: PathBuf = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let parent = target
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));

        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(event) = res {
                // Solo eventos del archivo observado (el watch es del
                // directorio, así que hay que filtrar por ruta).
                if !event.paths.iter().any(|p| p == &target) {
                    return;
                }
                // Nos interesan modificaciones de contenido y creaciones
                // (algunos editores reescriben el archivo completo al
                // guardar). Ignoramos Modify(Metadata) puro: un `touch` no
                // debería forzar una recarga completa.
                let relevant = match &event.kind {
                    EventKind::Create(_) => true,
                    EventKind::Modify(ModifyKind::Metadata(_)) => false,
                    EventKind::Modify(_) => true,
                    _ => false,
                };
                if relevant {
                    // Ignoramos el error si el receptor ya no existe.
                    let _ = tx.send(());
                }
            }
        })?;

        watcher.watch(&parent, RecursiveMode::NonRecursive)?;

        Ok(Self {
            _watcher: watcher,
            rx,
            last_event: Mutex::new(None),
        })
    }

    /// Devuelve `true` cuando el archivo cambió y lleva al menos [`DEBOUNCE`]
    /// sin volver a cambiar (tiempo de calma). Drena todos los eventos
    /// pendientes en cada llamada y solo señala una recarga por ráfaga.
    pub fn changed(&self) -> bool {
        // Drena el canal: un ráfaga de N eventos cuenta como uno solo.
        let mut saw_event = false;
        while self.rx.try_recv().is_ok() {
            saw_event = true;
        }

        if saw_event {
            // Evento fresco: arranca (o reinicia) la ventana de calma.
            *self.last_event.lock().unwrap() = Some(Instant::now());
            return false;
        }

        let mut last = self.last_event.lock().unwrap();
        if let Some(t) = *last {
            if t.elapsed() >= DEBOUNCE {
                // Consumido: la próxima ráfaga vuelve a necesitar calma.
                *last = None;
                return true;
            }
        }
        false
    }
}
