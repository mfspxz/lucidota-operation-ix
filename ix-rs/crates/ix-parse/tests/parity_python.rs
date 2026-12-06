//! Compatibility tests ported from upstream
//! `core-ingestion/src/__tests__/queries.python.test.ts` (Apache-2.0,
//! Copyright 2026 Ix Infrastructure Inc.).
//!
//! Ported: the cases whose assertions are parse-level (query captures +
//! upstream's parse-level naming/import rules).
//! NOT ported (receiver/type inference — the ix-symbols phase, listed
//! in the Phase 2 report): 'resolves qualifier from constructor call
//! assignment (Pattern 1)', 'substitutes typed and constructor-assigned
//! receivers inside a method', the `User.save` substituted edge in the
//! first case, and the keyword-argument REFERENCES case.

use ix_parse::{parse_file, Lang, Predicate};

fn has_rel(r: &ix_parse::ParseResult, src: &str, dst: &str, pred: Predicate) -> bool {
    r.relationships
        .iter()
        .any(|x| x.src == src && x.dst == dst && x.predicate == pred)
}

// Upstream: 'captures classes, functions, imports, inheritance, and attribute calls'
// (parse-level assertions only; the substituted User.save edge is deferred)
#[test]
fn python_full_case_parse_level() {
    let src = r#"
from .models import User
from package.helpers import helper

class Service(BaseService):
    def run(self, value: User):
        helper()
        value.save()

def top_level():
    return Service()
"#;
    let r = parse_file("/repo/example.py", src, Lang::Python).unwrap();
    let names: Vec<&str> = r.entities.iter().map(|e| e.name.as_str()).collect();
    for expected in ["Service", "run", "top_level"] {
        assert!(names.contains(&expected), "missing entity {expected}: {names:?}");
    }
    // from .models import User -> module edge (dst = last segment, raw kept)
    assert!(
        r.relationships.iter().any(|x| x.predicate == Predicate::Imports
            && x.src == "example.py"
            && x.dst == "models"
            && x.import_raw.as_deref() == Some(".models")),
        "missing IMPORTS example.py->models raw=.models: {:?}",
        r.relationships
    );
    assert!(has_rel(&r, "example.py", "User", Predicate::Imports));
    assert!(
        r.import_bindings.iter().any(|b| b.pkg == ".models"
            && b.local == "User"
            && b.imported == "User"),
        "missing import binding for User: {:?}",
        r.import_bindings
    );
    assert!(
        r.relationships.iter().any(|x| x.predicate == Predicate::Imports
            && x.src == "example.py"
            && x.dst == "package.helpers"
            && x.import_raw.as_deref() == Some("package.helpers")),
        "missing IMPORTS example.py->package.helpers: {:?}",
        r.relationships
    );
    assert!(has_rel(&r, "Service", "BaseService", Predicate::Extends));
    assert!(
        r.relationships.iter().any(|x| x.predicate == Predicate::Calls
            && x.src == "Service.run"
            && x.dst == "helper"
            && x.bare_call),
        "missing bare CALLS Service.run->helper: {:?}",
        r.relationships
    );
    assert!(
        r.relationships.iter().any(|x| x.predicate == Predicate::Calls
            && x.src == "Service.run"
            && x.dst == "save"
            && x.member_call),
        "missing member CALLS Service.run->save: {:?}",
        r.relationships
    );
}

// Upstream: 'preserves the module path for from-dot imports'
#[test]
fn python_from_dot_import() {
    let src = "from . import utils\n\ndef caller():\n    return utils.target()\n";
    let r = parse_file("/repo/pkg/caller.py", src, Lang::Python).unwrap();
    assert!(
        r.relationships.iter().any(|x| x.predicate == Predicate::Imports
            && x.src == "caller.py"
            && x.dst == "utils"
            && x.import_raw.as_deref() == Some(".utils")),
        "missing IMPORTS caller.py->utils raw=.utils: {:?}",
        r.relationships
    );
    assert!(
        r.import_bindings.iter().any(|b| b.pkg == ".utils"
            && b.local == "utils"
            && b.imported == "utils"),
        "missing binding .utils/utils: {:?}",
        r.import_bindings
    );
}

// Upstream: 'preserves Python from-import aliases as local bindings'
#[test]
fn python_from_import_alias_binding() {
    let src = "from .utils import target as local\n\ndef caller():\n    return local()\n";
    let r = parse_file("/repo/pkg/caller.py", src, Lang::Python).unwrap();
    assert!(
        r.import_bindings.iter().any(|b| b.pkg == ".utils"
            && b.local == "local"
            && b.imported == "target"),
        "missing alias binding: {:?}",
        r.import_bindings
    );
}

// Upstream: 'records import a.b as m as an IMPORTS edge and a module alias'
// (parse-level assertions; the m.load CALLS assertion is included —
//  the qualifier is the alias itself at parse level)
#[test]
fn python_import_as_alias() {
    let src = "import pkg.sub.mod as m\nimport os.path\n\ndef main():\n    return m.load()\n";
    let r = parse_file("/repo/app/main.py", src, Lang::Python).unwrap();
    assert!(
        r.relationships.iter().any(|x| x.predicate == Predicate::Imports
            && x.src == "main.py"
            && x.dst == "pkg.sub.mod"
            && x.import_raw.as_deref() == Some("pkg.sub.mod")
            && x.import_aliased),
        "missing aliased IMPORTS main.py->pkg.sub.mod: {:?}",
        r.relationships
    );
    assert!(
        r.relationships.iter().any(|x| x.predicate == Predicate::Imports
            && x.src == "main.py"
            && x.dst == "os.path"
            && x.import_raw.as_deref() == Some("os.path")
            && !x.import_aliased),
        "missing plain IMPORTS main.py->os.path: {:?}",
        r.relationships
    );
    assert_eq!(
        r.import_aliases.get("m").map(|s| s.as_str()),
        Some("pkg.sub.mod")
    );
    assert!(has_rel(&r, "main", "m.load", Predicate::Calls));
}
