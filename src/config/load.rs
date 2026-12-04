/*
 * MIT License
 *
 * Copyright (c) 2026 Roberto Leinardi
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */

//! Loading: the file and the environment into the untyped tree, then the walker. A file that
//! cannot be read at all is a [`LoadError`]; everything else is a [`Problem`] in the [`Draft`].

use std::io;
use std::path::{Path, PathBuf};

use config_layer::yaml::{self, Booleans, FileError, MissingFile};
use config_layer::{EnvOverlay, EnvVar, Location, Source, Unseparated};

use super::Problem;
pub use super::decode::Draft;
use super::decode::{ENV_KEYS, ENV_LIST_KEYS, SECTIONS, decode, render_parent};

/// The configuration file read when `--config` is not given. A missing file at this path is an
/// empty configuration, which validation then refuses for its missing required keys.
pub const DEFAULT_PATH: &str = "/etc/gotilert/config.yaml";

/// The start of every environment variable gotilert reads.
pub const ENV_PREFIX: &str = "GOTILERT_";

/// Separates key levels in a variable name; a single underscore stays in a key name.
const ENV_NESTING: &str = "__";

/// A configuration file that cannot be loaded at all. No variant holds the file's content: a
/// YAML error keeps only where it happened, since the parser's own message can quote the text.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    /// A file given explicitly with `--config` does not exist.
    #[error("configuration file not found: {}", path.display())]
    FileNotFound {
        /// The path given.
        path: PathBuf,
    },
    /// The file cannot be read.
    #[error("cannot read the configuration file {}: {source}", path.display())]
    Read {
        /// The path read.
        path: PathBuf,
        /// Why it could not be read.
        source: io::Error,
    },
    /// The file is not valid YAML, holds a duplicate key, or is not a mapping.
    #[error("invalid YAML in the configuration file {}{}", path.display(), at(*location))]
    Yaml {
        /// The path read.
        path: PathBuf,
        /// Where the parser stopped, when it says.
        location: Option<Location>,
    },
}

fn at(location: Option<Location>) -> String {
    location.map_or_else(String::new, |location| format!(" at {location}"))
}

/// Reads the configuration from the YAML file at `path` and the process environment.
/// `explicit` says whether `path` was given with `--config`: a missing file is an error then,
/// and an empty configuration at the default path.
///
/// # Errors
///
/// A [`LoadError`] for a file that cannot be read or parsed; keys that do not decode are listed
/// in [`Draft::problems`].
pub fn load(path: &Path, explicit: bool) -> Result<Draft, LoadError> {
    load_from(path, explicit, &config_layer::process_environment())
}

/// [`load`] with the environment given as name and value pairs instead of read from the process,
/// so tests can run in parallel.
///
/// # Errors
///
/// As [`load`].
pub fn load_from(
    path: &Path,
    explicit: bool,
    environment: &[(String, String)],
) -> Result<Draft, LoadError> {
    let missing = if explicit {
        MissingFile::Refused
    } else {
        MissingFile::Empty
    };
    let mut tree = yaml::read_file(path, missing, Booleans::AnyCase).map_err(|error| {
        let path = path.to_owned();
        match error {
            FileError::NotFound { .. } => LoadError::FileNotFound { path },
            FileError::Read { source, .. } => LoadError::Read { path, source },
            FileError::Yaml { source, .. } => LoadError::Yaml {
                path,
                location: source.location(),
            },
            // FileError is non_exhaustive; a kind added later is reported without its text.
            _ => LoadError::Read {
                path,
                source: io::Error::other("the file could not be read"),
            },
        }
    })?;
    let overlay = env_overlay().overlay(environment.iter().map(|(name, value)| (name, value)));
    config_layer::merge(&mut tree, overlay.tree);
    let mut draft = decode(&tree, path);
    draft
        .problems
        .extend(overlay.unknown.iter().map(unknown_variable));
    draft.ignored_env = overlay.ignored;
    // Stable, so the problems of one key keep the order they were found in.
    draft
        .problems
        .sort_by(|left, right| left.key.cmp(&right.key));
    Ok(draft)
}

/// The overlay: `GOTILERT_ALERTMANAGER__BASIC_AUTH__USERNAME` is
/// `alertmanager.basic_auth.username`. Only the scalar keys and the `defaults.labels` map are
/// known; a label name keeps its case. A variable without `__` is not configuration (a stamp or a
/// service link) and is ignored.
fn env_overlay() -> EnvOverlay<'static> {
    EnvOverlay::new(ENV_PREFIX, ENV_NESTING, Unseparated::Ignored, |path| {
        let joined = path.join(".");
        ENV_KEYS.contains(&joined.as_str()) || is_label(path)
    })
    .map_paths(|path| path == ["defaults", "labels"])
}

fn is_label(path: &[&str]) -> bool {
    matches!(path, ["defaults", "labels", _])
}

/// The problem of a variable whose path no key has: reported under its deepest known section,
/// by the variable's name, never by its value or its unknown segments.
fn unknown_variable(variable: &EnvVar) -> Problem {
    let source = Source::Environment {
        variable: variable.name.clone(),
    };
    let segments: Vec<&str> = variable.path.iter().map(String::as_str).collect();
    if let Some(list) = ENV_LIST_KEYS
        .iter()
        .find(|key| segments.starts_with(&key.split('.').collect::<Vec<_>>()))
    {
        return Problem::new(
            *list,
            source,
            format!(
                "{list} is read from the configuration file only: the environment cannot set a list"
            ),
        );
    }
    let parent = (0..segments.len())
        .rev()
        .map(|end| segments[..end].join("."))
        .find(|prefix| prefix.is_empty() || SECTIONS.contains(&prefix.as_str()))
        .unwrap_or_default();
    Problem::new(
        render_parent(&parent),
        source,
        format!("unknown key under {}", render_parent(&parent)),
    )
}
