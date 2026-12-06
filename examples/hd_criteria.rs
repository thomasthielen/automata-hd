//! Draws random two-layer HD-tNCWs (or, as a baseline, uniformly random tDCWs), minimizes them
//! and checks the sufficient criteria for d-size = hd-size against an exact DBP search. Writes one
//! CSV row per sample (UTF-8) to stdout or to the file given by `out`, and a summary to stderr.
//!
//! ```shell
//! cargo run --release --features random --example hd_criteria -- samples=1500 out=hd.csv
//! cargo run --release --features spot,random --example hd_criteria -- spot   # also asks Spot
//! cargo run --release --features random --example hd_criteria -- generator=uniform size=8 alpha=0.4
//! ```
//!
//! Arguments (all optional, as `key=value`): `generator` (`layered` (default) for
//! [`LayeredNcw::random`], `uniform` for [`generate_random_dcw`]), `samples` (default 1000),
//! `seed` (0; sample `i` uses seed `seed + i`), `symbols` (2), `max_prunings` (10000), `out`
//! (stdout). For `layered`: `layer1` (4; the Layer-1 size of each sample is drawn from
//! `1..=layer1`), `children` (3), `safe` (0.75). For `uniform`: `size` (5; states before
//! removing unreachable ones), `alpha` (0.3; probability of an `α`-transition). For `spot`:
//! `spot_timeout` (600; seconds per SAT minimization, `0` skips it, so that only equivalence is
//! checked).
//!
//! Flags: `spot` cross-checks every sample with Spot's `autfilt` (needs the feature `spot`, see
//! [`automata::spot`]) and adds the columns `spot_minimal`, `spot_prunings`, `spot_d` and
//! `spot_d_total`; `automata` adds the columns `minimal_hd_tncw` and `minimal_tdcw`.
//!
//! Unknown arguments, invalid values and options without effect (e.g. `layer1` with
//! `generator=uniform`) are errors. The first line on stderr records the commit (`git describe`,
//! `-dirty` for uncommitted changes) and all effective arguments, followed by the version of
//! `autfilt` with `spot`.
//!
//! Columns:
//! - `seed`: the seed of the sample; `layer1_size`, `ncw_size`: Layer-1 size (empty for
//!   `uniform`) and number of states of the generated tNCW.
//! - `hd`: number of states of the canonical minimal HD-tNCW `C`, without the implicit rejecting
//!   sink (see [`NCW::minimize`]).
//! - `empty_residual`: `1` iff the language `L` is nonempty and has an empty residual (see
//!   [`HdCharacteristics::has_empty_residual`]), i.e. iff a total automaton for `L` needs a
//!   rejecting sink, and `0` otherwise (also for `L = ∅`); `hd_total`: the size of a minimal
//!   total HD-tNCW, with the sink counted, i.e. `hd + empty_residual`.
//! - `classes`, `safe_components`, `cells`: the numbers of language classes, safe components and
//!   nonempty cells of `C`; `max_class_size`: the size of the largest class of `C` (the sink
//!   would be a class of its own, so this is the same in both conventions);
//!   `max_maximal_states`: the largest number of maximal states of a cell (a cell has a maximum
//!   iff this is 1).
//! - `deterministic`, `cell`, `successor`: whether the criterion holds (`1`/`0`);
//!   `deterministic` is the trivial criterion (`C` is deterministic), see [`Criterion`].
//! - `d_eq_hd`: `1` if `C` is DBP (d = hd), `0` if not (d > hd), empty if the search was skipped
//!   as there are more than `max_prunings` candidate prunings (`candidate_prunings`).
//! - `witness`: what certifies d = hd: the cyclic pruning (`cell`), the successor pruning
//!   (`successor`) or the search (`search`); empty if d > hd or undecided.
//! - `spot_minimal`: whether Spot finds `C` equivalent to the generated tNCW (`equivalent`,
//!   `DIFFERENT` or `error`). This checks [`NCW::minimize`] independently of the containment
//!   game that it and all checks of this crate use.
//! - `spot_prunings`: the same for every pruning that was constructed and verified (cyclic,
//!   successor, search); `equivalent` only if Spot confirms all of them, empty if there is none.
//! - `spot_d`: unless a pruning certifies d = hd, the size of a minimal tDCW computed by Spot
//!   ([`Spot::min_dcw`](automata::spot::Spot::min_dcw), SAT-based), without a rejecting sink as
//!   for `hd`; empty if `spot_timeout=0`, `timeout` if it took longer than `spot_timeout`
//!   seconds (via coreutils `timeout` appended to the launcher), `none` if no tDCW exists,
//!   `error` if Spot failed. Spot's tDCW is checked to be equivalent to the generated tNCW.
//!   `spot_d_total`: `spot_d + empty_residual`, the size of a minimal total tDCW, if `spot_d` is
//!   a number, and otherwise the same as `spot_d`.
//! - `minimal_hd_tncw` is `C`, and `minimal_tdcw` the witness (same state numbering), written as
//!   `init q` followed by the transitions `q-σ->p` (safe) and `q-σ=>p` (`α`).
//!
//! Anomalies, i.e. a pruning that is not equivalent or not `α`-saturated, or a criterion that
//! holds although d > hd, would contradict the thesis; they are reported on stderr. With
//! `spot`, so are disagreements with Spot: `C` or a pruning that Spot finds not equivalent, a
//! tDCW from Spot that is not equivalent, or `spot_d` < hd, or `spot_d` = hd for a `C` that the
//! search found not DBP.

use automata::alphabet::CharAlphabet;
use automata::automaton::NCW;
use automata::automaton::{Criterion, CyclicPruning, HdCharacteristics, Pruning, SuccessorPruning};
use automata::random::{LayeredNcw, LayeredParameters, generate_random_dcw};
use automata::{Pointed, TransitionSystem};
use rand::{Rng, SeedableRng, rngs::StdRng};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::Display;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::process::{Command, ExitCode};
use std::str::FromStr;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = Args::parse(std::env::args().skip(1))?;
    let generator: String = args.get("generator", "layered".to_string())?;
    let samples: u64 = args.get("samples", 1000)?;
    let seed: u64 = args.get("seed", 0)?;
    let symbols: usize = args.get("symbols", 2)?;
    let max_prunings: u128 = args.get("max_prunings", 10000)?;
    let generator = match generator.as_str() {
        "layered" => Generator::Layered {
            layer1: args.get("layer1", 4)?,
            parameters: LayeredParameters {
                symbols,
                layer1_size: 1,
                max_children: args.get("children", 3)?,
                safe_probability: args.get("safe", 0.75)?,
            },
        },
        "uniform" => {
            let size: usize = args.get("size", 5)?;
            let alpha: f64 = args.get("alpha", 0.3)?;
            if size == 0 || !(0.0..=1.0).contains(&alpha) {
                return Err("`uniform` needs size >= 1 and alpha in [0, 1]".into());
            }
            Generator::Uniform { size, alpha }
        }
        other => return Err(format!("unknown generator `{other}`").into()),
    };
    let spot = args.flag("spot");
    if spot && !cfg!(feature = "spot") {
        return Err("the flag `spot` needs the feature `spot`".into());
    }
    let spot_timeout: u64 = if spot {
        args.get("spot_timeout", 600)?
    } else {
        0
    };
    let automata = args.flag("automata");
    let out_path = args.optional("out");
    args.check_all_used()?;

    eprintln!("hd_criteria {} | {}", commit(), args.used.join(" "));
    if spot {
        eprintln!("{}", spot_version()?);
    }
    let mut out: Box<dyn Write> = match out_path {
        Some(path) => Box::new(BufWriter::new(File::create(path)?)),
        None => Box::new(BufWriter::new(std::io::stdout().lock())),
    };

    let mut header = vec![
        "seed",
        "layer1_size",
        "ncw_size",
        "hd",
        "empty_residual",
        "hd_total",
        "classes",
        "max_class_size",
        "safe_components",
        "cells",
        "max_maximal_states",
    ];
    header.extend(Criterion::ALL.map(|c| c.name()));
    header.extend(["d_eq_hd", "witness", "candidate_prunings"]);
    if spot {
        header.extend(["spot_minimal", "spot_prunings", "spot_d", "spot_d_total"]);
    }
    if automata {
        header.extend(["minimal_hd_tncw", "minimal_tdcw"]);
    }
    writeln!(out, "{}", header.join(","))?;

    let mut summary = Summary::default();
    for sample in 0..samples {
        let seed = seed + sample;
        let rng = &mut StdRng::seed_from_u64(seed);
        let (layer1_size, ncw): (String, NCW) = match generator {
            Generator::Uniform { size, alpha } => {
                let dcw = generate_random_dcw(symbols, size, alpha, rng);
                (String::new(), dcw.into_ncw())
            }
            Generator::Layered { layer1, parameters } => {
                let parameters = LayeredParameters {
                    layer1_size: rng.gen_range(1..=layer1.max(1)),
                    ..parameters
                };
                let layered = LayeredNcw::random(parameters, rng)
                    .map_err(|e| format!("invalid parameters: {e}"))?;
                (layered.layer1_size().to_string(), layered.to_ncw())
            }
        };
        let hd = ncw
            .hd_characteristics(max_prunings)
            .map_err(|e| format!("seed {seed}: {e}"))?;
        for anomaly in anomalies(&hd) {
            eprintln!("seed {seed}: {anomaly}");
            summary.anomalies += 1;
        }
        let spot_checks = if spot {
            let checks = spot_checks(&ncw, &hd, spot_timeout);
            for anomaly in checks.anomalies(&hd) {
                eprintln!("seed {seed}: {anomaly}");
                summary.anomalies += 1;
            }
            checks
        } else {
            SpotChecks::default()
        };
        summary.add(&hd, &spot_checks);

        let empty_residual = hd.has_empty_residual();
        let mut row = vec![
            seed.to_string(),
            layer1_size,
            ncw.size().to_string(),
            hd.hd().to_string(),
            (empty_residual as u8).to_string(),
            hd.hd_total().to_string(),
            hd.classes.len().to_string(),
            hd.max_class_size().to_string(),
            hd.components.len().to_string(),
            hd.cells.len().to_string(),
            hd.cells
                .iter()
                .map(|c| c.maxima.len())
                .max()
                .unwrap_or(0)
                .to_string(),
        ];
        row.extend(Criterion::ALL.map(|c| (hd.holds(c) as u8).to_string()));
        row.push(match hd.d_equals_hd() {
            Some(d_eq_hd) => (d_eq_hd as u8).to_string(),
            None => String::new(),
        });
        row.push(witness(&hd).to_string());
        row.push(hd.prunings.to_string());
        if spot {
            row.push(spot_checks.minimal.to_string());
            row.push(spot_checks.prunings.to_string());
            row.push(spot_checks.d.clone());
            row.push(match spot_checks.d.parse::<usize>() {
                Ok(d) => (d + empty_residual as usize).to_string(),
                Err(_) => spot_checks.d.clone(),
            });
        }
        if automata {
            row.push(transitions(&hd.minimal));
            row.push(match &hd.pruning {
                Pruning::Found(dcw) => transitions(dcw),
                _ => String::new(),
            });
        }
        writeln!(out, "{}", row.join(","))?;
    }
    out.flush()?;
    summary.print(samples);
    Ok(())
}

/// The generator of the samples, with its parameters.
#[derive(Clone, Copy)]
enum Generator {
    /// [`LayeredNcw::random`], with a Layer-1 size drawn from `1..=layer1` per sample.
    Layered {
        layer1: usize,
        parameters: LayeredParameters,
    },
    /// [`generate_random_dcw`].
    Uniform { size: usize, alpha: f64 },
}

/// The command-line arguments: options `key=value` and flags `key`.
struct Args {
    options: BTreeMap<String, String>,
    flags: BTreeSet<String>,
    /// the options and the flags read so far
    read_options: BTreeSet<String>,
    read_flags: BTreeSet<String>,
    /// the options and flags read so far, with their effective values
    used: Vec<String>,
}

impl Args {
    fn parse(args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut parsed = Self {
            options: BTreeMap::new(),
            flags: BTreeSet::new(),
            read_options: BTreeSet::new(),
            read_flags: BTreeSet::new(),
            used: vec![],
        };
        for arg in args {
            let new = match arg.split_once('=') {
                Some((key, value)) => parsed
                    .options
                    .insert(key.to_string(), value.to_string())
                    .is_none(),
                None => parsed.flags.insert(arg.clone()),
            };
            if !new {
                return Err(format!("argument `{arg}` is given twice"));
            }
        }
        Ok(parsed)
    }

    /// The value of the option `key`, or `default` if it is not given.
    fn get<T: FromStr + Display>(&mut self, key: &str, default: T) -> Result<T, String> {
        self.read_options.insert(key.to_string());
        let value = match self.options.get(key) {
            Some(value) => value
                .parse()
                .map_err(|_| format!("invalid value `{value}` for `{key}`"))?,
            None => default,
        };
        self.used.push(format!("{key}={value}"));
        Ok(value)
    }

    /// The value of the option `key`, if it is given and not empty.
    fn optional(&mut self, key: &str) -> Option<String> {
        self.read_options.insert(key.to_string());
        let value = self.options.get(key).filter(|v| !v.is_empty()).cloned()?;
        self.used.push(format!("{key}={value}"));
        Some(value)
    }

    /// Whether the flag `key` is given.
    fn flag(&mut self, key: &str) -> bool {
        self.read_flags.insert(key.to_string());
        let given = self.flags.contains(key);
        if given {
            self.used.push(key.to_string());
        }
        given
    }

    /// Fails if an argument was given that was not read, as it is unknown or has no effect.
    fn check_all_used(&self) -> Result<(), String> {
        let options = self
            .options
            .keys()
            .filter(|k| !self.read_options.contains(*k));
        let flags = self.flags.iter().filter(|k| !self.read_flags.contains(*k));
        let unused: Vec<&str> = options.chain(flags).map(String::as_str).collect();
        if unused.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "unknown arguments, or arguments without effect here: {}",
                unused.join(" ")
            ))
        }
    }
}

/// The commit of this crate, as given by `git describe`, with `-dirty` if there are uncommitted
/// changes, or `unknown commit` if `git` fails.
fn commit() -> String {
    Command::new("git")
        .args(["-C", env!("CARGO_MANIFEST_DIR")])
        .args([
            "describe", "--tags", "--always", "--dirty", "--match", "thesis-*",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown commit".to_string())
}

/// The version of Spot, or an error if it cannot be run.
#[cfg(feature = "spot")]
fn spot_version() -> Result<String, String> {
    automata::spot::Spot::from_env()
        .version()
        .map_err(|e| format!("the flag `spot` needs Spot: {e}"))
}

#[cfg(not(feature = "spot"))]
fn spot_version() -> Result<String, String> {
    Err("the flag `spot` needs the feature `spot`".to_string())
}

/// What certifies d = hd: `cell` (the cyclic pruning), `successor` (the successor pruning),
/// `search`, or `""` if d > hd or the search was skipped.
fn witness(hd: &HdCharacteristics) -> &'static str {
    if hd.cyclic.verified().is_some() {
        "cell"
    } else if hd.successor.verified().is_some() {
        "successor"
    } else if let Pruning::Found(_) = hd.pruning {
        "search"
    } else {
        ""
    }
}

/// Outcomes that contradict the thesis (or indicate a bug).
fn anomalies(hd: &HdCharacteristics) -> Vec<String> {
    let mut anomalies = vec![];
    match &hd.cyclic {
        CyclicPruning::NotSaturated {
            state,
            symbol,
            target,
        } => anomalies.push(format!(
            "C is not α-saturated: {state} -{symbol}=> {target} is missing (cyclic pruning)"
        )),
        CyclicPruning::NotEquivalent(_) => {
            anomalies.push("the cyclic pruning is not equivalent to C".into())
        }
        _ => {}
    }
    match &hd.successor {
        SuccessorPruning::NotSaturated {
            state,
            symbol,
            target,
        } => anomalies.push(format!(
            "C is not α-saturated: {state} -{symbol}=> {target} is missing (successor pruning)"
        )),
        SuccessorPruning::NotEquivalent(_) => {
            anomalies.push("the successor pruning is not equivalent to C".into())
        }
        _ => {}
    }
    for c in hd.refuted() {
        anomalies.push(format!("the {} criterion holds although d > hd", c.name()));
    }
    anomalies
}

/// The transitions of an automaton as `q-σ->p` (safe) and `q-σ=>p` (`α`), initial state first.
/// Used for the minimal automaton and for the deterministic witness.
fn transitions<T>(c: &T) -> String
where
    T: TransitionSystem<StateIndex = u32, EdgeColor = bool, Alphabet = CharAlphabet> + Pointed,
{
    let mut edges: Vec<String> = vec![format!("init {}", c.initial())];
    for q in c.state_indices() {
        for (_, sym, alpha, p) in c.transitions_from(q).into_iter().flatten() {
            edges.push(format!("{q}-{sym}{}{p}", if alpha { "=>" } else { "->" }));
        }
    }
    edges.join(" ")
}

/// The results of the Spot cross-checks of one sample, see the columns `spot_*`.
#[derive(Default)]
struct SpotChecks {
    minimal: &'static str,
    prunings: &'static str,
    /// the number of prunings that Spot found equivalent and the number of the others
    pruning_counts: (usize, usize),
    d: String,
    /// whether Spot's minimal tDCW is equivalent to the input, if it computed one
    d_equivalent: Option<&'static str>,
}

impl SpotChecks {
    fn anomalies(&self, hd: &HdCharacteristics) -> Vec<String> {
        let mut anomalies = vec![];
        if self.minimal == "DIFFERENT" {
            anomalies.push("Spot: C is not equivalent to the generated tNCW".to_string());
        }
        if self.prunings == "DIFFERENT" {
            anomalies.push("Spot: a verified pruning is not equivalent".to_string());
        }
        if self.d_equivalent == Some("DIFFERENT") {
            anomalies.push("Spot: its minimal tDCW is not equivalent".to_string());
        }
        if let Ok(d) = self.d.parse::<usize>() {
            if d < hd.hd() {
                anomalies.push(format!("Spot: d = {d} < hd = {}", hd.hd()));
            }
            if d == hd.hd() && hd.d_equals_hd() == Some(false) {
                anomalies.push(format!("Spot: d = hd = {d}, but C is not DBP"));
            }
        }
        anomalies
    }
}

#[cfg(feature = "spot")]
fn spot_checks(ncw: &NCW, hd: &HdCharacteristics, timeout: u64) -> SpotChecks {
    use automata::spot::{Spot, SpotError};

    let spot = Spot::from_env();
    let verdict = |result: Result<bool, SpotError>| match result {
        Ok(true) => "equivalent",
        Ok(false) => "DIFFERENT",
        Err(e) => {
            eprintln!("Spot failed: {e}");
            "error"
        }
    };
    let mut checks = SpotChecks {
        minimal: verdict(spot.equivalent(ncw, &hd.minimal)),
        ..SpotChecks::default()
    };

    // every verified pruning, each distinct one only once
    let mut prunings: Vec<&automata::automaton::DCW> = vec![];
    let found = match &hd.pruning {
        Pruning::Found(dcw) => Some(dcw),
        _ => None,
    };
    for dcw in [hd.cyclic.verified(), hd.successor.verified(), found]
        .into_iter()
        .flatten()
    {
        if !prunings.iter().any(|p| transitions(*p) == transitions(dcw)) {
            prunings.push(dcw);
        }
    }
    for dcw in &prunings {
        match verdict(spot.equivalent(ncw, *dcw)) {
            "equivalent" => checks.pruning_counts.0 += 1,
            other => {
                checks.pruning_counts.1 += 1;
                if checks.prunings != "DIFFERENT" {
                    checks.prunings = other;
                }
            }
        }
    }
    if checks.prunings.is_empty() && !prunings.is_empty() {
        checks.prunings = "equivalent";
    }

    // `spot_timeout=0` skips the SAT minimization (coreutils `timeout 0` would mean no limit)
    if hd.d_equals_hd() != Some(true) && timeout > 0 {
        // the launcher of `Spot::from_env`, followed by coreutils `timeout`
        let mut launcher: Vec<String> = match std::env::var(Spot::ENV) {
            Ok(launcher) => launcher.split_whitespace().map(String::from).collect(),
            Err(_) if cfg!(windows) => vec!["wsl".into(), "-e".into()],
            Err(_) => vec![],
        };
        launcher.extend(["timeout".to_string(), timeout.to_string()]);
        checks.d = match Spot::with_launcher(launcher).min_dcw(ncw) {
            Ok(Some(dcw)) => {
                checks.d_equivalent = Some(verdict(spot.equivalent(ncw, &dcw)));
                // without states of empty language, i.e. without a rejecting sink, as for `hd`
                let mut without_sink = dcw.into_ncw();
                without_sink.remove_empty_states();
                without_sink.size().to_string()
            }
            Ok(None) => "none".to_string(),
            Err(SpotError::Failed {
                status: Some(124), ..
            }) => "timeout".to_string(),
            Err(e) => {
                eprintln!("Spot failed: {e}");
                "error".to_string()
            }
        };
    }
    checks
}

#[cfg(not(feature = "spot"))]
fn spot_checks(_: &NCW, _: &HdCharacteristics, _: u64) -> SpotChecks {
    SpotChecks::default()
}

#[derive(Default)]
struct Summary {
    dbp: usize,
    not_dbp: usize,
    unknown: usize,
    /// per criterion: (holds, fails although d = hd)
    criteria: BTreeMap<Criterion, (usize, usize)>,
    /// samples with d = hd per witness
    witnesses: BTreeMap<&'static str, usize>,
    anomalies: usize,
    /// samples whose `C` Spot found equivalent, and the others
    spot_minimal: (usize, usize),
    /// prunings that Spot found equivalent, and the others
    spot_prunings: (usize, usize),
    /// `(hd, d_eq_hd, spot_d, empty_residual)` of the samples for which Spot computed d
    spot_d: Vec<(usize, Option<bool>, String, bool)>,
}

impl Summary {
    fn add(&mut self, hd: &HdCharacteristics, spot: &SpotChecks) {
        match hd.d_equals_hd() {
            Some(true) => self.dbp += 1,
            Some(false) => self.not_dbp += 1,
            None => self.unknown += 1,
        }
        let only_sufficient = hd.only_sufficient();
        for c in Criterion::ALL {
            let entry = self.criteria.entry(c).or_default();
            entry.0 += hd.holds(c) as usize;
            entry.1 += only_sufficient.contains(&c) as usize;
        }
        let witness = witness(hd);
        if !witness.is_empty() {
            *self.witnesses.entry(witness).or_default() += 1;
        }
        match spot.minimal {
            "" => {}
            "equivalent" => self.spot_minimal.0 += 1,
            _ => self.spot_minimal.1 += 1,
        }
        self.spot_prunings.0 += spot.pruning_counts.0;
        self.spot_prunings.1 += spot.pruning_counts.1;
        if !spot.d.is_empty() {
            self.spot_d.push((
                hd.hd(),
                hd.d_equals_hd(),
                spot.d.clone(),
                hd.has_empty_residual(),
            ));
        }
    }

    fn print(&self, samples: u64) {
        eprintln!(
            "{samples} samples: d = hd {}, d > hd {}, undecided {}",
            self.dbp, self.not_dbp, self.unknown
        );
        for (c, (holds, only_sufficient)) in &self.criteria {
            eprintln!(
                "  {:<13} holds {holds:>6} | fails although d = hd {only_sufficient:>6}",
                c.name()
            );
        }
        let witnesses: Vec<String> = self
            .witnesses
            .iter()
            .map(|(name, count)| format!("{name} {count}"))
            .collect();
        eprintln!("  witness for d = hd: {}", witnesses.join(", "));
        if self.anomalies > 0 {
            eprintln!("  ANOMALIES: {}", self.anomalies);
        }
        if self.spot_minimal.0 + self.spot_minimal.1 > 0 {
            eprintln!(
                "  Spot: C equivalent for {} samples, different or failed for {}",
                self.spot_minimal.0, self.spot_minimal.1
            );
            eprintln!(
                "  Spot: {} prunings equivalent, {} different or failed",
                self.spot_prunings.0, self.spot_prunings.1
            );
            for (hd, d_eq_hd, d, empty_residual) in &self.spot_d {
                let search = match d_eq_hd {
                    Some(false) => "not DBP",
                    _ => "undecided",
                };
                let sink = if *empty_residual {
                    " (without sink; +1 each with it)"
                } else {
                    ""
                };
                eprintln!("  Spot: hd = {hd} ({search}), d = {d}{sink}");
            }
        }
    }
}
