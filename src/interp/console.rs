//! Where a program's `print` goes and where its `read_line` comes from.
//!
//! A run is deterministic unless its host says otherwise, so by default what a
//! program prints is captured and reported with its result, and its input is
//! empty. `fgx run <file>` connects `main` to the real standard streams, and a
//! notebook shows what a cell prints among that cell's displays.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, Read, Write};

use super::Display;

/// What the console is connected to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConsoleMode {
    /// Output is kept and reported with the run's result; input is empty.
    #[default]
    Captured,
    /// The process's standard streams.
    Live,
    /// Output joins the displays of the notebook cell that printed it; input
    /// is empty.
    Displays,
}

#[derive(Default)]
pub(super) struct Console {
    pub(super) mode: ConsoleMode,
    out: RefCell<String>,
    err: RefCell<String>,
    /// In `Displays` mode, the index of the display printed text is being
    /// appended to, and that text so far.
    stream: Cell<Option<usize>>,
    stream_text: RefCell<String>,
}

impl Console {
    pub(super) fn new(mode: ConsoleMode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }

    /// Write text to standard output, or to standard error.
    pub(super) fn write(
        &self,
        to_error: bool,
        text: &str,
        displays: &RefCell<Vec<Display>>,
    ) -> Result<(), String> {
        match self.mode {
            ConsoleMode::Captured => {
                let sink = if to_error { &self.err } else { &self.out };
                sink.borrow_mut().push_str(text);
                Ok(())
            }
            ConsoleMode::Live => {
                // Flushed as written, so output and errors interleave as the
                // program produced them and nothing is lost if it traps.
                let written = if to_error {
                    let mut stream = std::io::stderr().lock();
                    stream
                        .write_all(text.as_bytes())
                        .and_then(|()| stream.flush())
                } else {
                    let mut stream = std::io::stdout().lock();
                    stream
                        .write_all(text.as_bytes())
                        .and_then(|()| stream.flush())
                };
                written.map_err(|error| format!("trap: io_write: {error}"))
            }
            ConsoleMode::Displays => {
                let mut displays = displays.borrow_mut();
                let mut so_far = self.stream_text.borrow_mut();
                // Text printed since the last display continues the same
                // display; anything shown in between starts a new one.
                let continues = self
                    .stream
                    .get()
                    .is_some_and(|index| index + 1 == displays.len());
                if !continues {
                    so_far.clear();
                    displays.push(Display {
                        mime: "text/plain".to_string(),
                        data: String::new(),
                        also: Vec::new(),
                    });
                    self.stream.set(Some(displays.len() - 1));
                }
                so_far.push_str(text);
                if let Some(display) = displays.last_mut() {
                    display.data = crate::json::string(&so_far);
                }
                Ok(())
            }
        }
    }

    /// The next line of input without its line ending, or `None` at the end.
    pub(super) fn read_line(&self) -> Result<Option<String>, String> {
        if self.mode != ConsoleMode::Live {
            return Ok(None);
        }
        let mut line = String::new();
        let read = std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|error| format!("trap: io_read: {error}"))?;
        if read == 0 {
            return Ok(None);
        }
        if line.ends_with('\n') {
            line.pop();
            if line.ends_with('\r') {
                line.pop();
            }
        }
        Ok(Some(line))
    }

    /// Everything left on the input.
    pub(super) fn read_input(&self) -> Result<String, String> {
        if self.mode != ConsoleMode::Live {
            return Ok(String::new());
        }
        let mut text = String::new();
        std::io::stdin()
            .lock()
            .read_to_string(&mut text)
            .map_err(|error| format!("trap: io_read: {error}"))?;
        Ok(text)
    }

    /// A notebook cell is starting: what it prints begins a new display.
    pub(super) fn start_cell(&self) {
        self.stream.set(None);
        self.stream_text.borrow_mut().clear();
    }

    /// What a captured run printed to standard output and standard error.
    pub(super) fn captured(&self) -> (String, String) {
        (self.out.borrow().clone(), self.err.borrow().clone())
    }
}
