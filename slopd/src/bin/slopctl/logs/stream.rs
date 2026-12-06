//! Own the log reader and child lifetime; options and rendering stay in `logs`.
//! Drop the bounded receiver before cancellation and joins to release a blocked sender.

use super::{LogsOptions, Mode, clean_log_line, source_command, write_log_line};
use std::io::{self, BufRead, BufReader, LineWriter, Write};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

const QUEUE_CAPACITY: usize = 256;

pub(super) fn run(options: LogsOptions, json: bool) -> Result<(), String> {
    let (sender, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
    // Docker preserves the container's stderr stream; the journal writes only stdout.
    let (child, worker) = spawn_command(
        source_command(options),
        sender,
        options.mode == Mode::Sidecar,
    )?;

    let stdout = io::stdout();
    let mut output = LineWriter::new(stdout.lock());
    let mut output_error = None;
    let mut result = Ok(());
    for event in &receiver {
        match event {
            LogEvent::Line(line) => {
                if let Err(e) = write_log_line(&mut output, &line, json) {
                    output_error = Some(e);
                    break;
                }
            }
            LogEvent::Finished(finished) => result = finished,
        }
    }

    // Release a sender waiting on a full queue before killing or joining.
    drop(receiver);
    // A process that follows logs can stay alive without new output.
    if output_error.is_some() {
        kill_child(&child);
    }
    drop(worker.join());

    if let Some(error) = output_error {
        if error.kind() == io::ErrorKind::BrokenPipe {
            return Ok(());
        }
        return Err(format!("writing logs: {error}"));
    }
    output.flush().map_err(|e| format!("writing logs: {e}"))?;
    result
}

enum LogEvent {
    Line(String),
    Finished(Result<(), String>),
}

type SharedChild = Arc<Mutex<std::process::Child>>;

fn spawn_command(
    mut command: std::process::Command,
    sender: mpsc::SyncSender<LogEvent>,
    capture_stderr: bool,
) -> Result<(SharedChild, thread::JoinHandle<()>), String> {
    let (output, writer) = io::pipe().map_err(|e| format!("creating log pipe: {e}"))?;
    if capture_stderr {
        // Share one pipe so both streams use the same rendering, backpressure
        // and cancellation.
        command.stderr(writer.try_clone().map_err(|e| e.to_string())?);
    }
    command.stdout(writer);
    let child = command
        .spawn()
        .map_err(|e| format!("starting daemon logs: {e}"))?;
    // Command retains its configured writers after spawning; release them so
    // the reader sees EOF when the child closes its streams.
    drop(command);
    let child = Arc::new(Mutex::new(child));
    let worker_child = Arc::clone(&child);
    let worker = thread::spawn(move || {
        let mut reader = BufReader::new(output);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let line = clean_log_line(std::mem::take(&mut line));
                    if sender.send(LogEvent::Line(line)).is_err() {
                        kill_child(&worker_child);
                        drop(wait_child(&worker_child));
                        return;
                    }
                }
                Err(e) => {
                    kill_child(&worker_child);
                    drop(wait_child(&worker_child));
                    drop(sender.send(LogEvent::Finished(Err(format!("reading daemon logs: {e}")))));
                    return;
                }
            }
        }

        let result = wait_child(&worker_child);
        drop(sender.send(LogEvent::Finished(result)));
    });
    Ok((child, worker))
}

fn kill_child(child: &SharedChild) {
    if let Ok(mut child) = child.lock() {
        drop(child.kill());
    }
}

fn wait_child(child: &SharedChild) -> Result<(), String> {
    wait_child_observed(child, || {})
}

fn wait_child_observed(child: &SharedChild, mut waiting: impl FnMut()) -> Result<(), String> {
    let status = loop {
        // Never hold the child mutex during a blocking wait. Cleanup retains
        // access to kill even after the reader sees EOF from a live source.
        let status = child
            .lock()
            .map_err(|_error| "waiting for daemon logs: child lock poisoned".to_string())?
            .try_wait()
            .map_err(|e| format!("waiting for daemon logs: {e}"))?;
        if let Some(status) = status {
            break status;
        }
        waiting();
        thread::sleep(Duration::from_millis(20));
    };
    if status.success() {
        Ok(())
    } else {
        Err(format!("daemon log command exited with {status}"))
    }
}

#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;
