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

//! The configuration's tests: the ported Go tests, the loader (file, environment, problems) and
//! the sentinels that prove no secret reaches a problem or a log line.

use std::path::{Path, PathBuf};

use super::{Config, Problem, load_from};

mod load;
mod secrets;
mod validate;

/// A planted secret: no problem, error or log line may ever contain it.
const SENTINEL: &str = "s3cr3t-sentinel";

/// The smallest valid configuration, as YAML.
const MINIMAL: &str = "\
alertmanager:
  url: http://alertmanager.example.local
defaults:
  ttl: 1h
  severity_from_priority:
    - { priority: 0, severity: info }
    - { priority: 1, severity: warning }
    - { priority: 2, severity: critical }
  labels:
    source: gotilert
";

/// A temporary directory holding `config.yaml` with `yaml`, and files beside it.
struct Scratch {
    dir: tempfile::TempDir,
}

impl Scratch {
    fn new(yaml: &str) -> Self {
        let scratch = Self {
            dir: tempfile::tempdir().expect("a temporary directory"),
        };
        scratch.write("config.yaml", yaml);
        scratch
    }

    #[expect(clippy::disallowed_methods, reason = "a test writes its fixture files")]
    fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::write(&path, content).expect("a fixture file");
        path
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("config.yaml")
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Loads and validates with `env` as the environment.
    fn load(&self, env: &[(&str, &str)]) -> Result<Config, Vec<Problem>> {
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        load_from(&self.config(), true, &env)
            .expect("a readable file")
            .validate()
    }
}

/// Loads and validates `yaml` with no environment.
fn load(yaml: &str) -> Result<Config, Vec<Problem>> {
    Scratch::new(yaml).load(&[])
}

/// The problems of `yaml`, as `key: rule` lines.
fn problems(yaml: &str) -> Vec<String> {
    problem_lines(load(yaml).expect_err("problems"))
}

fn problem_lines(problems: Vec<Problem>) -> Vec<String> {
    problems
        .into_iter()
        .map(|problem| format!("{}: {}", problem.key, problem.rule))
        .collect()
}
