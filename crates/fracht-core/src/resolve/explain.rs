//! Words pubgrub's proof that no selection exists.
//!
//! pubgrub's reporter decides the order of the steps; everything it prints is
//! phrased here, in terms of published versions and of the requirements as
//! their authors wrote them.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use pubgrub::{
    DefaultStringReporter, DerivationTree, Derived, External, Map, ReportFormatter, Reporter, Term,
    VersionSet,
};

use super::versions::Versions;
use super::{Catalog, Constraint, Node, Rejection};
use crate::name::PackageName;
use crate::version::{Version, VersionReq};

const LISTED_AVAILABLE_VERSIONS: usize = 5;
/// The wording and pubgrub's reporter recurse once per step of the proof,
/// and a registry decides how long a chain of requirements is.
const MAX_EXPLAINED_DEPTH: usize = 256;
const MAX_EXPLAINED_STEPS: usize = 4096;
const LISTED_DEAD_ENDS: usize = 5;
/// How far a proof too long to word is searched for the facts it ends in.
const MAX_SEARCHED_STEPS: usize = 1_000_000;

/// The custom fact attached to a tree node is its finished wording.
type Tree = DerivationTree<Node, Versions, String>;
type Fact = External<Node, Versions, String>;
type Terms = Map<Node, Term<Versions>>;
type Mentions = RefCell<BTreeMap<PackageName, BTreeSet<Version>>>;

pub(super) fn explain<E: std::error::Error + 'static>(
    tree: Tree,
    catalog: &Catalog<'_, E>,
) -> String {
    let wording =
        Wording { catalog, explained: Mentions::default(), passed_over: Mentions::default() };
    if let Some(dead_ends) = too_long(&tree) {
        let text = wording.too_long(&dead_ends);
        dismantle(tree);
        return text;
    }
    let mut text = match wording.spell_out(&tree) {
        DerivationTree::External(fact) => {
            because("Because", &[wording.format_external(&fact)], &wording.dead_end())
        }
        tree @ DerivationTree::Derived(_) => {
            DefaultStringReporter::report_with_formatter(&tree, &wording)
        }
    };

    let explained = wording.explained.take();
    let mut asides = Vec::new();
    for (package, mut versions) in wording.passed_over.take() {
        if let Some(explained) = explained.get(&package) {
            versions.retain(|version| !explained.contains(version));
        }
        asides.extend(wording.rejections(&package, &versions));
    }
    if !asides.is_empty() {
        text.push('\n');
    }
    for aside in asides {
        text.push_str(&format!("\nNot considered: {aside}."));
    }
    text
}

/// `None` if the proof is short enough to be worded, else the facts it
/// ends in, as far as they were reached.
fn too_long(tree: &Tree) -> Option<Vec<&Fact>> {
    let mut dead_ends = Vec::new();
    let mut steps = 0;
    let mut too_long = false;
    let mut stack = vec![(tree, 1)];
    while let Some((tree, depth)) = stack.pop() {
        steps += 1;
        too_long |= depth > MAX_EXPLAINED_DEPTH || steps > MAX_EXPLAINED_STEPS;
        if too_long && (dead_ends.len() == LISTED_DEAD_ENDS || steps > MAX_SEARCHED_STEPS) {
            break;
        }
        match tree {
            DerivationTree::Derived(derived) => {
                stack.push((&derived.cause2, depth + 1));
                stack.push((&derived.cause1, depth + 1));
            }
            DerivationTree::External(fact) if is_dead_end(fact) => {
                if dead_ends.len() < LISTED_DEAD_ENDS {
                    dead_ends.push(fact);
                }
            }
            DerivationTree::External(_) => {}
        }
    }
    too_long.then_some(dead_ends)
}

fn is_dead_end(fact: &Fact) -> bool {
    match fact {
        External::FromDependencyOf(_, _, _, allowed) => *allowed == Versions::empty(),
        External::NoVersions(..) | External::Custom(..) => true,
        External::NotRoot(..) => false,
    }
}

/// Drops a tree without recursing once per step, which a deep tree would
/// overflow the stack with.
fn dismantle(tree: Tree) {
    let mut stack = vec![tree];
    while let Some(tree) = stack.pop() {
        if let DerivationTree::Derived(derived) = tree {
            stack.extend(Arc::into_inner(derived.cause1));
            stack.extend(Arc::into_inner(derived.cause2));
        }
    }
}

struct Wording<'a, E> {
    catalog: &'a Catalog<'a, E>,
    /// Rejected versions whose rejection is a step of the proof.
    explained: Mentions,
    /// Rejected versions that a quoted requirement would otherwise have
    /// allowed. The proof does not need them, but a reader wonders why a newer
    /// version was not taken.
    passed_over: Mentions,
}

struct Phrase {
    text: String,
    plural: bool,
}

impl Phrase {
    fn verb(&self, singular: &'static str, plural: &'static str) -> &'static str {
        if self.plural { plural } else { singular }
    }
}

/// A statement, with what it is about split off where a following statement
/// of the same subject can share the beginning: `a 1.0.0 depends on` + `b ^2`.
struct Clause {
    text: String,
    object: Option<String>,
}

/// The versions of a package that declare the same requirements on another.
struct Declaration {
    requirements: Vec<Constraint>,
    versions: Vec<Version>,
}

impl Declaration {
    fn allows(&self, version: &Version) -> bool {
        self.requirements.iter().all(|requirement| requirement.allows(version))
    }
}

/// ` with feature `tls``, or nothing for the package itself.
fn suffix(node: &Node) -> String {
    node.feature.as_ref().map(|feature| format!(" with feature `{feature}`")).unwrap_or_default()
}

impl<E: std::error::Error + 'static> Wording<'_, E> {
    fn root(&self) -> &PackageName {
        self.catalog.request.root
    }

    fn dead_end(&self) -> String {
        format!("the dependencies of {} cannot be satisfied", self.root())
    }

    fn too_long(&self, dead_ends: &[&Fact]) -> String {
        let mut causes: Vec<String> = Vec::new();
        let texts = dead_ends.iter().map(|fact| match fact {
            External::FromDependencyOf(package, dependents, dependency, _) => format!(
                "{} and {}",
                self.format_external(fact),
                self.unmet(package, dependents, dependency)
            ),
            _ => self.format_external(fact),
        });
        for text in texts {
            if !causes.contains(&text) {
                causes.push(text);
            }
        }
        let consequence = format!(
            "{} through a chain of more than {MAX_EXPLAINED_DEPTH} requirements \
             or {MAX_EXPLAINED_STEPS} steps, too long to explain here",
            self.dead_end()
        );
        if causes.is_empty() {
            return format!("In short, {consequence}.");
        }
        because("Because", &causes, &consequence)
    }

    /// The search only reports that a requirement has no usable match, as a
    /// dependency on the empty set. This puts the reason next to it, as a
    /// step of its own: the package is unknown, nothing matches, or what
    /// matches was rejected.
    fn spell_out(&self, tree: &Tree) -> Tree {
        match tree {
            DerivationTree::External(External::FromDependencyOf(
                package,
                dependents,
                dependency,
                allowed,
            )) if *allowed == Versions::empty() => {
                let reason = self.unmet(package, dependents, dependency);
                DerivationTree::Derived(Derived {
                    terms: Map::from_iter([(package.clone(), Term::Positive(dependents.clone()))]),
                    shared_id: None,
                    cause1: Arc::new(tree.clone()),
                    cause2: Arc::new(DerivationTree::External(External::Custom(
                        dependency.clone(),
                        Versions::empty(),
                        reason,
                    ))),
                })
            }
            DerivationTree::External(_) => tree.clone(),
            DerivationTree::Derived(derived) => DerivationTree::Derived(Derived {
                terms: derived.terms.clone(),
                shared_id: derived.shared_id,
                cause1: Arc::new(self.spell_out(&derived.cause1)),
                cause2: Arc::new(self.spell_out(&derived.cause2)),
            }),
        }
    }

    fn unmet(&self, package: &Node, dependents: &Versions, dependency: &Node) -> String {
        if package.name == dependency.name {
            return "that requirement excludes the version it comes from".to_owned();
        }
        let declarations = self.declarations(package, dependents, dependency);
        let dependency = &dependency.name;
        let rejected = self.rejected(dependency, &declarations);
        if let Some(reason) = self.rejections(dependency, &rejected) {
            self.explained.borrow_mut().entry(dependency.clone()).or_default().extend(rejected);
            return reason;
        }

        let known = self.known(dependency);
        let Some(newest) = known.last() else {
            return format!("{dependency} was not found in any source");
        };
        let available = if known.len() > LISTED_AVAILABLE_VERSIONS {
            format!("the newest of {} versions is {newest}", known.len())
        } else {
            let versions: Vec<String> = known.iter().map(Version::to_string).collect();
            format!("available: {}", versions.join(", "))
        };
        // `VersionReq::matches` refuses a pre-release unless the requirement
        // names one. That rule is what excluded a version if the same version
        // without its pre-release tag would have matched.
        let pre_release_passed_over = known.iter().any(|version| {
            let mut release = version.clone();
            release.pre = semver::Prerelease::EMPTY;
            !version.pre.is_empty() && declarations.iter().any(|d| d.allows(&release))
        });
        let hint = if pre_release_passed_over {
            "; a pre-release only matches a requirement that names one"
        } else {
            ""
        };
        format!("{dependency} has no matching version ({available}{hint})")
    }

    fn declarations(
        &self,
        package: &Node,
        dependents: &Versions,
        dependency: &Node,
    ) -> Vec<Declaration> {
        let mut declarations: Vec<Declaration> = Vec::new();
        let listing = self.catalog.fetched(&package.name);
        let candidates = listing.iter().flat_map(|listing| listing.usable.iter().rev());
        for candidate in candidates.filter(|candidate| dependents.contains(&candidate.version)) {
            let requirements: Vec<Constraint> = self
                .catalog
                .requirements_of(package, candidate)
                .unwrap_or_default()
                .into_iter()
                .filter(|(node, _)| node == dependency)
                .map(|(_, constraint)| constraint)
                .collect();
            match declarations.iter_mut().find(|same| same.requirements == requirements) {
                Some(declaration) => declaration.versions.push(candidate.version.clone()),
                None => declarations
                    .push(Declaration { requirements, versions: vec![candidate.version.clone()] }),
            }
        }
        declarations
    }

    fn rejected(&self, package: &PackageName, declarations: &[Declaration]) -> BTreeSet<Version> {
        let listing = self.catalog.fetched(package);
        listing
            .iter()
            .flat_map(|listing| &listing.rejected)
            .map(|(version, _)| version)
            .filter(|version| declarations.iter().any(|declaration| declaration.allows(version)))
            .cloned()
            .collect()
    }

    /// Why each of `versions` was rejected, or `None` if there are none.
    fn rejections(&self, package: &PackageName, versions: &BTreeSet<Version>) -> Option<String> {
        let listing = self.catalog.fetched(package)?;
        let mut by_reason: BTreeMap<Rejection, Vec<Version>> = BTreeMap::new();
        for (version, reason) in listing.rejected.iter().rev().filter(|(v, _)| versions.contains(v))
        {
            by_reason.entry(*reason).or_default().push(version.clone());
        }

        let mut needs_newer_standard = false;
        let clauses: Vec<String> = by_reason
            .iter()
            .map(|(reason, versions)| {
                let subject = self.named_package(package, versions, "and");
                match reason {
                    Rejection::Yanked => {
                        format!("{} {} yanked", subject.text, subject.verb("was", "were"))
                    }
                    Rejection::NeedsStd(needed) => {
                        needs_newer_standard = true;
                        let verb = subject.verb("requires", "require");
                        format!("{} {verb} {needed}", subject.text)
                    }
                }
            })
            .collect();
        if clauses.is_empty() {
            return None;
        }
        let mut text = clauses.join(" and ");
        if needs_newer_standard && let Some(project) = self.catalog.request.cxx_std {
            text.push_str(&format!(", but the project is set to {project}"));
        }
        Some(text)
    }

    /// Every version the source listed, usable or not, oldest first.
    fn known(&self, package: &PackageName) -> Vec<Version> {
        let Some(listing) = self.catalog.fetched(package) else { return Vec::new() };
        let mut known: Vec<Version> = listing
            .usable
            .iter()
            .map(|candidate| &candidate.version)
            .chain(listing.rejected.iter().map(|(version, _)| version))
            .cloned()
            .collect();
        known.sort();
        known
    }

    fn within(&self, package: &Node, set: &Versions, joiner: &str) -> Phrase {
        let listing = self.catalog.fetched(&package.name);
        let versions: Vec<Version> = listing
            .iter()
            .flat_map(|listing| listing.usable.iter().rev())
            .map(|candidate| &candidate.version)
            .filter(|version| set.contains(version))
            .cloned()
            .collect();
        self.named(package, &versions, joiner)
    }

    /// `versions` is sorted, oldest first. Three or more neighbors are
    /// written as `1.0.0 to 1.4.0`; a run ends where the source lists a
    /// version in between that is not meant.
    fn named(&self, node: &Node, versions: &[Version], joiner: &str) -> Phrase {
        let mut phrase = self.named_package(&node.name, versions, joiner);
        phrase.text.push_str(&suffix(node));
        phrase
    }

    fn named_package(&self, package: &PackageName, versions: &[Version], joiner: &str) -> Phrase {
        if package == self.root() {
            return Phrase { text: package.to_string(), plural: false };
        }
        let known = self.known(package);
        let position = |version: &Version| known.binary_search(version).ok();
        let runs = versions
            .chunk_by(|earlier, later| position(later) == position(earlier).map(|at| at + 1));

        let mut items = Vec::new();
        for run in runs {
            match run {
                [first, _, .., last] => items.push(format!("{first} to {last}")),
                _ => items.extend(run.iter().map(Version::to_string)),
            }
        }
        if items.is_empty() {
            return Phrase { text: format!("no version of {package}"), plural: false };
        }
        Phrase { text: format!("{package} {}", list(&items, joiner)), plural: versions.len() > 1 }
    }

    fn dependency(
        &self,
        package: &Node,
        dependents: &Versions,
        node: &Node,
        allowed: &Versions,
    ) -> Vec<Clause> {
        let declarations = self.declarations(package, dependents, node);
        let dependency = &node.name;
        if *allowed != Versions::empty() {
            let rejected = self.rejected(dependency, &declarations);
            self.passed_over.borrow_mut().entry(dependency.clone()).or_default().extend(rejected);
        }
        declarations
            .iter()
            .map(|declaration| {
                let dependent = self.named(package, &declaration.versions, "and");
                let verb = dependent.verb("depends on", "depend on");
                let specific: Vec<String> = declaration
                    .requirements
                    .iter()
                    .filter_map(|requirement| match requirement {
                        Constraint::Req(req) if *req == VersionReq::STAR => None,
                        Constraint::Req(req) => Some(req.to_string()),
                        Constraint::Exactly(version) => Some(format!("={version}")),
                        Constraint::Nothing => Some("no version".to_owned()),
                    })
                    .collect();
                let wanted = if specific.is_empty() {
                    format!("any version of {dependency}{}", suffix(node))
                } else {
                    format!("{dependency} {}{}", specific.join(", "), suffix(node))
                };
                Clause { text: format!("{} {verb}", dependent.text), object: Some(wanted) }
            })
            .collect()
    }

    /// Facts in the order given, except that requirements of one dependent
    /// share their subject: `myapp depends on a ^1 and b ^2`.
    fn facts(&self, facts: &[&Fact]) -> Vec<String> {
        let mut clauses: Vec<Clause> = Vec::new();
        for fact in facts {
            let text = match fact {
                External::FromDependencyOf(package, dependents, dependency, allowed) => {
                    clauses.extend(self.dependency(package, dependents, dependency, allowed));
                    continue;
                }
                External::NotRoot(package, _) => {
                    format!("{} is the project being built", package.name)
                }
                External::NoVersions(package, _) => {
                    format!("{}{} has no version left to try", package.name, suffix(package))
                }
                External::Custom(_, _, wording) => wording.clone(),
            };
            clauses.push(Clause { text, object: None });
        }

        let mut texts: Vec<String> = Vec::new();
        let mut previous: Option<&Clause> = None;
        for clause in &clauses {
            match (&clause.object, texts.last_mut()) {
                (Some(object), Some(text))
                    if previous.is_some_and(|previous| {
                        previous.object.is_some() && previous.text == clause.text
                    }) =>
                {
                    text.push_str(&format!(" and {object}"));
                }
                (Some(object), _) => texts.push(format!("{} {object}", clause.text)),
                (None, _) => texts.push(clause.text.clone()),
            }
            previous = Some(clause);
        }
        texts
    }
}

fn list(items: &[String], joiner: &str) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} {joiner} {last}", rest.join(", ")),
    }
}

fn because(opening: &str, causes: &[String], consequence: &str) -> String {
    format!("{opening} {}, {consequence}.", causes.join(" and "))
}

impl<E: std::error::Error + 'static> ReportFormatter<Node, Versions, String> for Wording<'_, E> {
    type Output = String;

    fn format_external(&self, external: &Fact) -> String {
        self.facts(&[external]).join(" and ")
    }

    fn format_terms(&self, terms: &Terms) -> String {
        let mut terms: Vec<(&Node, &Term<Versions>)> = terms.iter().collect();
        terms.sort_by_key(|(package, _)| *package);

        let mut conflicting = Vec::new();
        let mut required = Vec::new();
        for (package, term) in terms {
            match term {
                // The root is always part of the selection, so it adds nothing
                // to the list of things that cannot be combined.
                Term::Positive(_) if package.name == *self.root() && package.feature.is_none() => {}
                Term::Positive(set) => conflicting.push(self.within(package, set, "and")),
                Term::Negative(set) => required.push(self.within(package, set, "or").text),
            }
        }
        let texts = |phrases: &[Phrase]| -> Vec<String> {
            phrases.iter().map(|phrase| phrase.text.clone()).collect()
        };

        match (conflicting.as_slice(), required.as_slice()) {
            ([], []) => self.dead_end(),
            ([only], []) => format!("{} cannot be used", only.text),
            ([first, second], []) => {
                let verb = first.verb("is", "are");
                format!("{} {verb} incompatible with {}", first.text, second.text)
            }
            (several, []) => {
                format!("{} cannot all be used together", list(&texts(several), "and"))
            }
            ([], required) => format!("{} requires {}", self.root(), list(required, "or")),
            ([only], required) => {
                let verb = only.verb("requires", "require");
                format!("{} {verb} {}", only.text, list(required, "or"))
            }
            (several, required) => format!(
                "{} together require {}",
                list(&texts(several), "and"),
                list(required, "or")
            ),
        }
    }

    fn explain_both_external(
        &self,
        external1: &Fact,
        external2: &Fact,
        current_terms: &Terms,
    ) -> String {
        because("Because", &self.facts(&[external1, external2]), &self.format_terms(current_terms))
    }

    fn explain_both_ref(
        &self,
        ref_id1: usize,
        derived1: &Derived<Node, Versions, String>,
        ref_id2: usize,
        derived2: &Derived<Node, Versions, String>,
        current_terms: &Terms,
    ) -> String {
        let causes = [
            format!("{} ({ref_id1})", self.format_terms(&derived1.terms)),
            format!("{} ({ref_id2})", self.format_terms(&derived2.terms)),
        ];
        because("Because", &causes, &self.format_terms(current_terms))
    }

    fn explain_ref_and_external(
        &self,
        ref_id: usize,
        derived: &Derived<Node, Versions, String>,
        external: &Fact,
        current_terms: &Terms,
    ) -> String {
        let causes = [
            format!("{} ({ref_id})", self.format_terms(&derived.terms)),
            self.format_external(external),
        ];
        because("Because", &causes, &self.format_terms(current_terms))
    }

    fn and_explain_external(&self, external: &Fact, current_terms: &Terms) -> String {
        because("And because", &self.facts(&[external]), &self.format_terms(current_terms))
    }

    fn and_explain_ref(
        &self,
        ref_id: usize,
        derived: &Derived<Node, Versions, String>,
        current_terms: &Terms,
    ) -> String {
        let cause = format!("{} ({ref_id})", self.format_terms(&derived.terms));
        because("And because", &[cause], &self.format_terms(current_terms))
    }

    fn and_explain_prior_and_external(
        &self,
        prior_external: &Fact,
        external: &Fact,
        current_terms: &Terms,
    ) -> String {
        because(
            "And because",
            &self.facts(&[prior_external, external]),
            &self.format_terms(current_terms),
        )
    }
}
