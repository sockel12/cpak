//! Words pubgrub's proof that no selection exists.
//!
//! The order of the steps is that of pubgrub's reporter, except that a step
//! that several conclusions share is explained once and referred to by its
//! number afterwards; pubgrub's reporter explains it again in some positions,
//! which multiplies with every level of sharing. Everything printed is
//! phrased here, in terms of published versions and of the requirements as
//! their authors wrote them.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use pubgrub::{DerivationTree, Derived, External, Map, ReportFormatter, Term, VersionSet};

use super::versions::Versions;
use super::{Catalog, Constraint, Node, Rejection, declares};
use crate::feature::FeatureName;
use crate::name::PackageName;
use crate::version::{Version, VersionReq};

const LISTED_AVAILABLE_VERSIONS: usize = 5;
/// The wording and the reporter recurse once per level of the proof, and a
/// registry decides how long a chain of requirements is.
const MAX_EXPLAINED_DEPTH: usize = 256;
const LISTED_DEAD_ENDS: usize = 5;
/// Of a longer explanation, the first steps show where it starts to fail and
/// the last how that reaches the project. Only the steps printed are worded.
const PRINTED_FIRST_STEPS: usize = 40;
const PRINTED_LAST_STEPS: usize = 10;

/// The custom fact attached to a tree node is its finished wording.
type Tree = DerivationTree<Node, Versions, String>;
type Step = Derived<Node, Versions, String>;
type Fact = External<Node, Versions, String>;
type Terms = Map<Node, Term<Versions>>;
type Mentions = RefCell<BTreeMap<PackageName, BTreeSet<Version>>>;

pub(super) fn explain<E: std::error::Error + 'static>(
    tree: Tree,
    catalog: &Catalog<'_, E>,
) -> String {
    let wording = Wording {
        catalog,
        explained: Mentions::default(),
        passed_over: Mentions::default(),
        requirements: RefCell::default(),
    };
    if let Some(dead_ends) = too_long(&tree) {
        let text = wording.too_long(&dead_ends);
        dismantle(tree);
        return text;
    }
    let spelled = wording.spell_out(&tree, &mut HashMap::new());
    let mut text = match &*spelled {
        DerivationTree::External(fact) => {
            because("Because", &[wording.format_external(fact)], &wording.dead_end())
        }
        DerivationTree::Derived(derived) => {
            let mut report = Report::new(derived);
            report.build(derived);
            wording.lines(&report.lines)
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

/// `None` if the proof is shallow enough to be worded, else the first facts
/// it ends in. Each shared step is visited once, so this takes as long as the
/// proof has distinct steps.
fn too_long(tree: &Tree) -> Option<Vec<&Fact>> {
    enum Visit<'t> {
        Enter(&'t Tree),
        Leave(&'t Step),
    }
    let mut dead_ends: Vec<&Fact> = Vec::new();
    let mut heights: HashMap<usize, usize> = HashMap::new();
    let mut computed: Vec<usize> = Vec::new();
    let mut stack = vec![Visit::Enter(tree)];
    while let Some(visit) = stack.pop() {
        match visit {
            Visit::Enter(DerivationTree::External(fact)) => {
                if is_dead_end(fact) && dead_ends.len() < LISTED_DEAD_ENDS {
                    dead_ends.push(fact);
                }
                computed.push(1);
            }
            Visit::Enter(DerivationTree::Derived(derived)) => {
                match derived.shared_id.and_then(|id| heights.get(&id)) {
                    Some(height) => computed.push(*height),
                    None => stack.extend([
                        Visit::Leave(derived),
                        Visit::Enter(&derived.cause2),
                        Visit::Enter(&derived.cause1),
                    ]),
                }
            }
            Visit::Leave(derived) => {
                let below = computed.pop().unwrap_or(0).max(computed.pop().unwrap_or(0));
                if let Some(id) = derived.shared_id {
                    heights.insert(id, below + 1);
                }
                computed.push(below + 1);
            }
        }
    }
    let height = computed.pop().unwrap_or(0);
    (height > MAX_EXPLAINED_DEPTH).then_some(dead_ends)
}

fn conclusion_key(terms: &Terms) -> String {
    let mut terms: Vec<String> =
        terms.iter().map(|(node, term)| format!("{node} {term}")).collect();
    terms.sort();
    terms.join("; ")
}

fn is_dead_end(fact: &Fact) -> bool {
    match fact {
        External::FromDependencyOf(_, _, _, allowed) => allowed.is_empty(),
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

/// One line of the explanation, before it is worded.
enum Line<'t> {
    Blank,
    Step { reason: Reason<'t>, terms: &'t Terms, number: Option<usize> },
}

enum Reason<'t> {
    BothExternal(&'t Fact, &'t Fact),
    BothRef(usize, &'t Step, usize, &'t Step),
    RefAndExternal(usize, &'t Step, &'t Fact),
    AndExternal(&'t Fact),
    AndRef(usize, &'t Step),
    AndPriorAndExternal(&'t Fact, &'t Fact),
}

/// pubgrub's `DefaultStringReporter`, with every shared conclusion explained
/// once: a step is only explained through [`Report::build`], which numbers it
/// if its conclusion is shared, and a numbered conclusion is always referred
/// to. A conclusion is shared if pubgrub marks the step as shared or if it
/// derived the same conclusion more than once, as it does after backtracking.
struct Report<'t> {
    lines: Vec<Line<'t>>,
    /// The conclusion of each step, as an index into the distinct ones.
    conclusions: HashMap<*const Step, usize>,
    shared: HashSet<usize>,
    numbers: HashMap<usize, usize>,
    last_number: usize,
}

impl<'t> Report<'t> {
    fn new(root: &'t Step) -> Self {
        let mut distinct: HashMap<String, usize> = HashMap::new();
        let mut conclusions = HashMap::new();
        let mut shared = HashSet::new();
        let mut stack = vec![root];
        while let Some(step) = stack.pop() {
            if conclusions.contains_key(&(step as *const Step)) {
                continue;
            }
            let count = distinct.len();
            let conclusion = *distinct.entry(conclusion_key(&step.terms)).or_insert(count);
            if conclusion < count || step.shared_id.is_some() {
                shared.insert(conclusion);
            }
            conclusions.insert(step as *const Step, conclusion);
            for cause in [&step.cause1, &step.cause2] {
                if let DerivationTree::Derived(derived) = &**cause {
                    stack.push(derived);
                }
            }
        }
        Self { lines: Vec::new(), conclusions, shared, numbers: HashMap::new(), last_number: 0 }
    }

    fn conclusion(&self, derived: &Step) -> Option<usize> {
        self.conclusions.get(&(derived as *const Step)).copied()
    }

    fn is_shared(&self, derived: &Step) -> bool {
        self.conclusion(derived).is_some_and(|conclusion| self.shared.contains(&conclusion))
    }

    fn number_of(&self, derived: &Step) -> Option<usize> {
        self.numbers.get(&self.conclusion(derived)?).copied()
    }

    fn push(&mut self, reason: Reason<'t>, terms: &'t Terms) {
        self.lines.push(Line::Step { reason, terms, number: None });
    }

    /// Numbers the last line.
    fn number(&mut self) -> usize {
        self.last_number += 1;
        if let Some(Line::Step { number, .. }) = self.lines.last_mut() {
            *number = Some(self.last_number);
        }
        self.last_number
    }

    fn build(&mut self, derived: &'t Step) {
        if self.number_of(derived).is_some() {
            return;
        }
        self.explain(derived);
        if let Some(conclusion) = self.conclusion(derived)
            && self.shared.contains(&conclusion)
            && !self.numbers.contains_key(&conclusion)
        {
            let number = self.number();
            self.numbers.insert(conclusion, number);
        }
    }

    fn explain(&mut self, current: &'t Step) {
        let terms = &current.terms;
        match (&*current.cause1, &*current.cause2) {
            (DerivationTree::External(first), DerivationTree::External(second)) => {
                self.push(Reason::BothExternal(first, second), terms);
            }
            (DerivationTree::Derived(derived), DerivationTree::External(external))
            | (DerivationTree::External(external), DerivationTree::Derived(derived)) => {
                match self.number_of(derived) {
                    Some(number) => {
                        self.push(Reason::RefAndExternal(number, derived, external), terms);
                    }
                    None => self.one_each(derived, external, terms),
                }
            }
            (DerivationTree::Derived(first), DerivationTree::Derived(second)) => {
                match (self.number_of(first), self.number_of(second)) {
                    (Some(one), Some(two)) => {
                        self.push(Reason::BothRef(one, first, two, second), terms);
                    }
                    (Some(one), None) => {
                        self.build(second);
                        self.push(Reason::AndRef(one, first), terms);
                    }
                    (None, Some(two)) => {
                        self.build(first);
                        self.push(Reason::AndRef(two, second), terms);
                    }
                    (None, None) => {
                        self.build(first);
                        let one = match self.number_of(first) {
                            Some(number) => number,
                            None => self.number(),
                        };
                        // Explaining the first may have explained the second.
                        match self.number_of(second) {
                            Some(two) => self.push(Reason::BothRef(one, first, two, second), terms),
                            None => {
                                self.lines.push(Line::Blank);
                                self.build(second);
                                self.push(Reason::AndRef(one, first), terms);
                            }
                        }
                    }
                }
            }
        }
    }

    /// `derived` is not explained yet.
    fn one_each(&mut self, derived: &'t Step, external: &'t Fact, terms: &'t Terms) {
        let prior = match (&*derived.cause1, &*derived.cause2) {
            (DerivationTree::Derived(prior), DerivationTree::External(prior_external))
            | (DerivationTree::External(prior_external), DerivationTree::Derived(prior))
                if !self.is_shared(derived) && self.number_of(prior).is_none() =>
            {
                Some((prior, prior_external))
            }
            _ => None,
        };
        match prior {
            // The two facts follow from the prior step in one sentence, so a
            // shared `derived` would get no line to be referred to by.
            Some((prior, prior_external)) => {
                self.build(prior);
                self.push(Reason::AndPriorAndExternal(prior_external, external), terms);
            }
            None => {
                self.build(derived);
                self.push(Reason::AndExternal(external), terms);
            }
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
    /// What each version of a node depends on, newest first, worked out once
    /// per node however many facts quote it.
    requirements: RefCell<HashMap<Node, Arc<Requirements>>>,
}

type Requirements = Vec<(Version, Vec<(Node, Constraint)>)>;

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
            "{} through a chain of more than {MAX_EXPLAINED_DEPTH} requirements, \
             too long to explain here",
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
    /// matches was rejected. A shared step is spelled out once and stays
    /// shared.
    fn spell_out(&self, tree: &Tree, done: &mut HashMap<usize, Arc<Tree>>) -> Arc<Tree> {
        let spelled = match tree {
            DerivationTree::External(External::FromDependencyOf(
                package,
                dependents,
                dependency,
                allowed,
            )) if allowed.is_empty() => {
                let reason = self.unmet(package, dependents, dependency);
                return Arc::new(DerivationTree::Derived(Derived {
                    terms: Map::from_iter([(package.clone(), Term::Positive(dependents.clone()))]),
                    shared_id: None,
                    cause1: Arc::new(tree.clone()),
                    cause2: Arc::new(DerivationTree::External(External::Custom(
                        dependency.clone(),
                        Versions::empty(),
                        reason,
                    ))),
                }));
            }
            DerivationTree::External(_) => return Arc::new(tree.clone()),
            DerivationTree::Derived(derived) => derived,
        };
        if let Some(known) = spelled.shared_id.and_then(|id| done.get(&id)) {
            return Arc::clone(known);
        }
        let tree = Arc::new(DerivationTree::Derived(Derived {
            terms: spelled.terms.clone(),
            shared_id: spelled.shared_id,
            cause1: self.spell_out(&spelled.cause1, done),
            cause2: self.spell_out(&spelled.cause2, done),
        }));
        if let Some(id) = spelled.shared_id {
            done.insert(id, Arc::clone(&tree));
        }
        tree
    }

    fn unmet(&self, package: &Node, dependents: &Versions, dependency: &Node) -> String {
        if package.name == dependency.name {
            return "that requirement excludes the version it comes from".to_owned();
        }
        let declarations = self.declarations(package, dependents, dependency);
        let lacking = self.lacking(dependency, &declarations);
        let feature = dependency.feature.as_ref();
        let dependency = &dependency.name;
        let rejected = self.rejected(dependency, &declarations);
        let rejections = self.rejections(dependency, &rejected);
        if rejections.is_some() {
            self.explained.borrow_mut().entry(dependency.clone()).or_default().extend(rejected);
        }
        let lacks =
            feature.and_then(|feature| self.lacks(dependency, feature, &lacking, &declarations));
        let reasons: Vec<String> = rejections.into_iter().chain(lacks).collect();
        if !reasons.is_empty() {
            return reasons.join(" and ");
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

    /// The usable versions that a requirement for a feature passed over
    /// because they do not declare it, oldest first.
    fn lacking(&self, dependency: &Node, declarations: &[Declaration]) -> Vec<Version> {
        let Some(listing) = self.catalog.fetched(&dependency.name) else { return Vec::new() };
        let Some(feature) = &dependency.feature else { return Vec::new() };
        let asks = |declaration: &Declaration, version: &Version| {
            declaration.allows(version)
                && declaration.requirements.iter().any(|r| matches!(r, Constraint::Declaring(_)))
        };
        listing
            .usable
            .iter()
            .rev()
            .filter(|candidate| !declares(candidate, feature))
            .filter(|candidate| declarations.iter().any(|d| asks(d, &candidate.version)))
            .map(|candidate| candidate.version.clone())
            .collect()
    }

    fn lacks(
        &self,
        package: &PackageName,
        feature: &FeatureName,
        lacking: &[Version],
        declarations: &[Declaration],
    ) -> Option<String> {
        if let [version] = lacking
            && let Some(candidate) = self.catalog.fetched(package)?.candidate(version)
        {
            let declared = if candidate.features.is_empty() {
                "it declares no features".to_owned()
            } else {
                format!("its features are {}", candidate.features.listed())
            };
            return Some(format!(
                "{package} {version} does not declare the feature `{feature}` ({declared})"
            ));
        }
        let versions = self.named_package(package, lacking, "and");
        let mut asked = declarations.iter().flat_map(|declaration| &declaration.requirements);
        let matching = match (asked.next(), asked.next()) {
            (Some(Constraint::Declaring(req)), None) if *req != VersionReq::STAR => {
                format!(" matching {req}")
            }
            _ => String::new(),
        };
        (!lacking.is_empty()).then(|| {
            format!(
                "no version of {package}{matching} declares the feature `{feature}` ({} {} not)",
                versions.text,
                versions.verb("does", "do")
            )
        })
    }

    fn declarations(
        &self,
        package: &Node,
        dependents: &Versions,
        dependency: &Node,
    ) -> Vec<Declaration> {
        let mut declarations: Vec<Declaration> = Vec::new();
        let all = self.requirements_of(package);
        for (version, requirements) in all.iter().filter(|(version, _)| dependents.holds(version)) {
            let requirements: Vec<Constraint> = requirements
                .iter()
                .filter(|(node, _)| node == dependency)
                .map(|(_, constraint)| constraint.clone())
                .collect();
            match declarations.iter_mut().find(|same| same.requirements == requirements) {
                Some(declaration) => declaration.versions.push(version.clone()),
                None => {
                    declarations.push(Declaration { requirements, versions: vec![version.clone()] })
                }
            }
        }
        declarations
    }

    fn requirements_of(&self, package: &Node) -> Arc<Requirements> {
        if let Some(known) = self.requirements.borrow().get(package) {
            return Arc::clone(known);
        }
        let listing = self.catalog.fetched(&package.name);
        let candidates = listing.iter().flat_map(|listing| listing.usable.iter().rev());
        let all: Requirements = candidates
            .map(|candidate| {
                let requirements =
                    self.catalog.requirements_of(package, candidate).unwrap_or_default();
                (candidate.version.clone(), requirements)
            })
            .collect();
        let all = Arc::new(all);
        self.requirements.borrow_mut().insert(package.clone(), Arc::clone(&all));
        all
    }

    fn lines(&self, lines: &[Line<'_>]) -> String {
        let steps = lines.iter().filter(|line| matches!(line, Line::Step { .. })).count();
        if steps <= PRINTED_FIRST_STEPS + PRINTED_LAST_STEPS {
            return lines.iter().map(|line| self.line(line)).collect::<Vec<_>>().join("\n");
        }
        let left_out = steps - PRINTED_FIRST_STEPS - PRINTED_LAST_STEPS;
        let mut text = Vec::new();
        let mut step = 0;
        for line in lines {
            if matches!(line, Line::Step { .. }) {
                step += 1;
            }
            if step <= PRINTED_FIRST_STEPS || step > PRINTED_FIRST_STEPS + left_out {
                text.push(self.line(line));
            } else if step == PRINTED_FIRST_STEPS + 1 && matches!(line, Line::Step { .. }) {
                text.push(String::new());
                text.push(format!(
                    "({left_out} more steps of this explanation are left out here.)"
                ));
                text.push(String::new());
            }
        }
        text.dedup_by(|later, earlier| later.is_empty() && earlier.is_empty());
        text.join("\n")
    }

    fn line(&self, line: &Line<'_>) -> String {
        let Line::Step { reason, terms, number } = line else { return String::new() };
        let text = match *reason {
            Reason::BothExternal(first, second) => self.explain_both_external(first, second, terms),
            Reason::BothRef(one, first, two, second) => {
                self.explain_both_ref(one, first, two, second, terms)
            }
            Reason::RefAndExternal(one, derived, external) => {
                self.explain_ref_and_external(one, derived, external, terms)
            }
            Reason::AndExternal(external) => self.and_explain_external(external, terms),
            Reason::AndRef(one, derived) => self.and_explain_ref(one, derived, terms),
            Reason::AndPriorAndExternal(prior, external) => {
                self.and_explain_prior_and_external(prior, external, terms)
            }
        };
        match number {
            Some(number) => format!("{text} ({number})"),
            None => text,
        }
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
            .filter(|version| set.holds(version))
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
        if !allowed.is_empty() {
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
                        Constraint::Req(req) | Constraint::Declaring(req)
                            if *req == VersionReq::STAR =>
                        {
                            None
                        }
                        Constraint::Req(req) | Constraint::Declaring(req) => Some(req.to_string()),
                        Constraint::Exactly(version) => Some(format!("={version}")),
                        Constraint::Nothing => Some("no version".to_owned()),
                    })
                    .collect();
                let replaced = declaration.requirements.iter().any(|requirement| {
                    matches!(requirement, Constraint::Req(_) | Constraint::Declaring(_))
                });
                let overridden = if replaced
                    && package.name != *dependency
                    && self.catalog.request.overrides.contains_key(dependency)
                {
                    " (overridden by [override])"
                } else {
                    ""
                };
                let only = self.conditions(&package.name, &declaration.versions, dependency);
                let wanted = if specific.is_empty() {
                    format!("any version of {dependency}{}{overridden}{only}", suffix(node))
                } else {
                    let specific = specific.join(", ");
                    format!("{dependency} {specific}{}{overridden}{only}", suffix(node))
                };
                Clause { text: format!("{} {verb}", dependent.text), object: Some(wanted) }
            })
            .collect()
    }

    /// ` (for cfg(windows))` if `versions` of `package` require `dependency`
    /// only under conditions: resolution takes such a requirement in on every
    /// system, so a conflict may come from a system other than this one.
    fn conditions(
        &self,
        package: &PackageName,
        versions: &[Version],
        dependency: &PackageName,
    ) -> String {
        let Some(listing) = self.catalog.fetched(package) else { return String::new() };
        let mut conditions: Vec<String> = Vec::new();
        for candidate in versions.iter().filter_map(|version| listing.candidate(version)) {
            let all = candidate.dependencies.iter().chain(&candidate.build_dependencies);
            for requirement in all.filter(|requirement| requirement.name == *dependency) {
                let Some(condition) = &requirement.condition else { return String::new() };
                let condition = condition.to_string();
                if !conditions.contains(&condition) {
                    conditions.push(condition);
                }
            }
        }
        if conditions.is_empty() {
            return String::new();
        }
        format!(" (for {})", conditions.join(" or "))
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
