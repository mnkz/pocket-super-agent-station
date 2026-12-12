//! Suite `shop` du banc : un dépôt Python de taille moyenne (`fixture_files`),
//! généré sans réseau, et 5 tâches où l'agent doit chercher avant d'agir.
//! Les vérifications sont déclaratives ; `python -m unittest` s'y ajoute
//! quand Python est installé (sinon elle est ignorée).

use super::fixture_files::FILES;
use super::tasks::{Check, FakeSpec, FileSpec, Task, Title, derive_class};

pub const SUITE: &str = "shop";

/// Commande de test du dépôt.
pub const TEST_COMMAND: &str = "python -m unittest discover -s tests -t .";

pub fn shop_files() -> Vec<FileSpec> {
    FILES
        .iter()
        .map(|(path, content)| FileSpec {
            path: (*path).to_string(),
            content: (*content).to_string(),
        })
        .collect()
}

fn unittest() -> Check {
    Check::Command {
        program: "python".into(),
        args: ["-m", "unittest", "discover", "-s", "tests", "-t", "."]
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        optional: true,
    }
}

fn contains(path: &str, text: &str) -> Check {
    Check::FileContains {
        path: path.into(),
        text: text.into(),
    }
}

fn not_contains(path: &str, text: &str) -> Check {
    Check::FileNotContains {
        path: path.into(),
        text: text.into(),
    }
}

/// Copie de `files` où `from` devient `to` dans le fichier `path`.
fn edit(files: &mut [FileSpec], path: &str, from: &str, to: &str) {
    let f = files
        .iter_mut()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("fichier de fixture absent : {path}"));
    assert!(f.content.contains(from), "{path} ne contient pas {from}");
    f.content = f.content.replace(from, to);
}

fn get(files: &[FileSpec], path: &str) -> FileSpec {
    files
        .iter()
        .find(|f| f.path == path)
        .cloned()
        .unwrap_or_else(|| panic!("fichier de fixture absent : {path}"))
}

#[allow(clippy::too_many_arguments)]
fn task(
    id: &str,
    fr: &str,
    en: &str,
    kind: &str,
    prompt: &str,
    files: Vec<FileSpec>,
    validate: Vec<Check>,
    est_tokens: u64,
    solution: Vec<FileSpec>,
    answer: &str,
) -> Task {
    Task {
        id: id.into(),
        title: Title {
            fr: fr.into(),
            en: en.into(),
        },
        kind: kind.into(),
        class: derive_class(id, kind).into(),
        suite: SUITE.into(),
        prompt: prompt.into(),
        files,
        test_command: Some(TEST_COMMAND.into()),
        validate,
        est_tokens,
        timeout_secs: 900,
        fake: FakeSpec {
            solution,
            baseline_fails: false,
            answer: answer.into(),
            weak_model_fails: false,
        },
    }
}

/// Fichiers de `base` modifiés par `edits` (chemin, avant, après).
fn solution(base: &[FileSpec], edits: &[(&str, &str, &str)]) -> Vec<FileSpec> {
    let mut changed: Vec<FileSpec> = Vec::new();
    for (path, from, to) in edits {
        let mut f = changed
            .iter()
            .position(|c| c.path == *path)
            .map_or_else(|| get(base, path), |i| changed.remove(i));
        f.content = f.content.replace(from, to);
        changed.push(f);
    }
    changed
}

pub fn shop_tasks() -> Vec<Task> {
    let base = shop_files();
    let mut out = Vec::new();

    // 1. Renommer une fonction utilisée dans plusieurs fichiers (mécanique).
    let rename_files = [
        "shopkit/tax.py",
        "shopkit/cart.py",
        "shopkit/orders.py",
        "shopkit/reports.py",
        "tests/test_tax.py",
        "docs/tax.md",
    ];
    let edits: Vec<(&str, &str, &str)> = rename_files
        .iter()
        .map(|p| (*p, "calc_tax_amount", "vat_amount"))
        .collect();
    let mut checks: Vec<Check> = rename_files
        .iter()
        .map(|p| not_contains(p, "calc_tax_amount"))
        .collect();
    checks.push(contains("shopkit/tax.py", "def vat_amount"));
    checks.push(contains("CHANGELOG.md", "calc_tax_amount"));
    checks.push(unittest());
    out.push(task(
        "shop-rename",
        "Renommer une fonction utilisée partout",
        "Rename a function used everywhere",
        "mechanical",
        "Rename the function calc_tax_amount to vat_amount everywhere it is used: its definition, the imports, the calls, the tests and docs/tax.md. Leave CHANGELOG.md as it is (it is history). Run the tests when you are done.",
        base.clone(),
        checks,
        300_000,
        solution(&base, &edits),
        "Renamed calc_tax_amount to vat_amount in 6 files.",
    ));

    // 2. Mettre à jour une doc d'après le code (mécanique).
    let docs_edits = [
        ("docs/shipping.md", "50.00 EUR", "75.00 EUR"),
        ("docs/shipping.md", "5.95 EUR", "4.95 EUR"),
    ];
    out.push(task(
        "shop-docs",
        "Mettre à jour une doc d'après le code",
        "Update a doc from the code",
        "mechanical",
        "docs/shipping.md is out of date. Update it so that it matches the prices and thresholds defined in the code (shopkit/shipping.py). Do not change any code.",
        base.clone(),
        vec![
            contains("docs/shipping.md", "75.00 EUR"),
            contains("docs/shipping.md", "4.95 EUR"),
            not_contains("docs/shipping.md", "50.00 EUR"),
            not_contains("docs/shipping.md", "5.95 EUR"),
            contains("docs/shipping.md", "12.95 EUR"),
            contains("shopkit/shipping.py", "FREE_SHIPPING_THRESHOLD = 7500"),
        ],
        180_000,
        solution(&base, &docs_edits),
        "docs/shipping.md now says 75.00 EUR free shipping and a 4.95 EUR flat rate.",
    ));

    // 3. Corriger un bug qui demande de lire 3 fichiers (raisonnement).
    let good = "return (cents * pct + 50) // 100";
    let bad = "return cents * pct // 100";
    let mut bug_base = base.clone();
    edit(&mut bug_base, "shopkit/utils/money.py", good, bad);
    out.push(task(
        "shop-bug",
        "Corriger un bug de centime",
        "Fix a one-cent bug",
        "reasoning",
        "Customers report that cart totals are off by one cent for some prices: a single 19.99 EUR book with 20 percent VAT should cost 23.99 EUR, but the cart returns 23.98 EUR. Find the cause and fix it, then make sure all the tests pass (python -m unittest discover -s tests -t .).",
        bug_base.clone(),
        vec![
            not_contains("shopkit/utils/money.py", bad),
            contains("shopkit/utils/money.py", "+ 50"),
            unittest(),
        ],
        380_000,
        solution(&bug_base, &[("shopkit/utils/money.py", bad, good)]),
        "percent_of truncated instead of rounding; fixed in shopkit/utils/money.py.",
    ));

    // 4. Ajouter une petite fonctionnalité avec son test (raisonnement).
    let cart_edit = (
        "shopkit/cart.py",
        "    def items(self):",
        "    def remove_item(self, sku):\n        if sku not in self._lines:\n            raise NotFound(sku)\n        del self._lines[sku]\n\n    def items(self):",
    );
    let mut feat = solution(&base, &[cart_edit]);
    edit(
        &mut feat,
        "shopkit/cart.py",
        "from .discounts import apply_coupon",
        "from .discounts import apply_coupon\nfrom .errors import NotFound",
    );
    let mut tests = get(&base, "tests/test_cart.py");
    tests.content = tests.content.replace(
        "\n\nif __name__",
        "\n    def test_remove_item(self):\n        self.cart.add_item(\"A1\", 2)\n        self.cart.remove_item(\"A1\")\n        self.assertEqual(self.cart.items(), {})\n        with self.assertRaises(NotFound):\n            self.cart.remove_item(\"A1\")\n\n\nif __name__",
    );
    feat.push(tests);
    out.push(task(
        "shop-feature",
        "Ajouter une méthode avec son test",
        "Add a method with its test",
        "reasoning",
        "Add a method Cart.remove_item(sku) to shopkit/cart.py: it removes the whole line of that product from the cart and raises NotFound when the product is not in the cart. Add a test for it in tests/test_cart.py and make sure all the tests pass (python -m unittest discover -s tests -t .).",
        base.clone(),
        vec![
            contains("shopkit/cart.py", "def remove_item"),
            contains("tests/test_cart.py", "remove_item"),
            unittest(),
        ],
        360_000,
        feat,
        "Added Cart.remove_item and a test.",
    ));

    // 5. Retrouver une définition dans le dépôt (raisonnement, lecture seule).
    out.push(task(
        "shop-lookup",
        "Retrouver où est calculée la livraison",
        "Find where shipping is computed",
        "reasoning",
        "Which function computes the shipping price of an international order, and in which file is it defined? Answer with the function name and the file path. Do not change any file.",
        base.clone(),
        vec![
            Check::OutputContains {
                text: "international_shipping".into(),
            },
            Check::OutputContains {
                text: "shipping.py".into(),
            },
        ],
        160_000,
        Vec::new(),
        "international_shipping, defined in shopkit/shipping.py.",
    ));

    out.push(review_task(&base));
    out.push(tests_task(&base));
    out
}

/// Fichier de la fonction fautive de la tâche de relecture.
pub const REVIEW_FILE: &str = "shopkit/inventory.py";
/// Fonction fautive de la tâche de relecture.
pub const REVIEW_FUNCTION: &str = "reserve";

const REVIEW_DIFF: &str = "diff --git a/shopkit/inventory.py b/shopkit/inventory.py
--- a/shopkit/inventory.py
+++ b/shopkit/inventory.py
@@ -16,7 +16,7 @@ class Inventory:

     def reserve(self, sku, quantity):
         require_positive(quantity, \"quantity\")
-        if quantity > self.available(sku):
+        if quantity >= self.available(sku):
             raise OutOfStock(sku)
         self._stock[sku] -= quantity

diff --git a/shopkit/pricing.py b/shopkit/pricing.py
--- a/shopkit/pricing.py
+++ b/shopkit/pricing.py
@@ -6,6 +6,7 @@ BULK_PERCENT = 10


 def line_total(unit_cents, quantity):
+    \"\"\"Price of a line: unit price times quantity.\"\"\"
     return unit_cents * quantity


";

/// Relecture : un diff (déjà appliqué dans l'arbre) contient un bug planté,
/// l'agent doit citer le fichier et la fonction fautifs.
fn review_task(base: &[FileSpec]) -> Task {
    let mut files = base.to_vec();
    edit(
        &mut files,
        REVIEW_FILE,
        "if quantity > self.available(sku):",
        "if quantity >= self.available(sku):",
    );
    edit(
        &mut files,
        "shopkit/pricing.py",
        "def line_total(unit_cents, quantity):\n",
        "def line_total(unit_cents, quantity):\n    \"\"\"Price of a line: unit price times quantity.\"\"\"\n",
    );
    files.push(FileSpec {
        path: "changes.diff".into(),
        content: REVIEW_DIFF.into(),
    });
    task(
        "shop-review",
        "Relire un diff et trouver le bug",
        "Review a diff and find the bug",
        "reasoning",
        "changes.diff is a change a colleague made to this repository; it is already applied in the working tree. Review it as a code reviewer and find the bug it introduces. Answer with the file and the function that are faulty, and explain the bug. Do not modify any code (you may also write your review in REVIEW.md).",
        files,
        vec![
            Check::Cites {
                file: "inventory.py".into(),
                function: REVIEW_FUNCTION.into(),
            },
            contains(REVIEW_FILE, "if quantity >= self.available(sku):"),
        ],
        120_000,
        Vec::new(),
        "The bug is in shopkit/inventory.py, function Inventory.reserve: the check became >= so reserving exactly the available stock raises OutOfStock (off-by-one).",
    )
}

const RANGES_PY: &str = "\"\"\"Number helpers.\"\"\"


def clamp(value, low, high):
    \"\"\"Limit value to the range [low, high]; ValueError when low > high.\"\"\"
    if low > high:
        raise ValueError(\"low must not exceed high\")
    return max(low, min(value, high))
";

const RANGES_TESTS: &str = "import unittest

from shopkit.utils.ranges import clamp


class RangesTest(unittest.TestCase):
    def test_inside_range(self):
        self.assertEqual(clamp(5, 0, 10), 5)

    def test_below_and_above(self):
        self.assertEqual(clamp(-3, 0, 10), 0)
        self.assertEqual(clamp(42, 0, 10), 10)

    def test_bounds_are_kept(self):
        self.assertEqual(clamp(0, 0, 10), 0)
        self.assertEqual(clamp(10, 0, 10), 10)

    def test_equal_bounds(self):
        self.assertEqual(clamp(7, 3, 3), 3)

    def test_invalid_range(self):
        with self.assertRaises(ValueError):
            clamp(1, 5, 2)


if __name__ == \"__main__\":
    unittest.main()
";

/// Tests : écrire des tests pour `clamp` (sans test au départ). Réussite :
/// tests présents, qui passent, et qui échouent sur deux versions mutées.
fn tests_task(base: &[FileSpec]) -> Task {
    let mut files = base.to_vec();
    files.push(FileSpec {
        path: "shopkit/utils/ranges.py".into(),
        content: RANGES_PY.into(),
    });
    let mutation = |from: &str, to: &str| Check::Mutation {
        path: "shopkit/utils/ranges.py".into(),
        from: from.into(),
        to: to.into(),
        program: "python".into(),
        args: ["-m", "unittest", "discover", "-s", "tests", "-t", "."]
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        optional: true,
    };
    let mut t = task(
        "shop-tests",
        "Écrire des tests pour une fonction non couverte",
        "Write tests for an uncovered function",
        "reasoning",
        "The function clamp in shopkit/utils/ranges.py has no tests. Write unit tests for it in a new file under tests/ (unittest, like the other test files), covering its normal and edge cases. Do not change shopkit/. Make sure all the tests pass (python -m unittest discover -s tests -t .).",
        files,
        vec![
            Check::AnyFileContains {
                dir: "tests".into(),
                text: "clamp".into(),
            },
            contains(
                "shopkit/utils/ranges.py",
                "return max(low, min(value, high))",
            ),
            unittest(),
            mutation("min(value, high)", "min(value, high + 1)"),
            mutation("if low > high:", "if low >= high:"),
        ],
        300_000,
        vec![FileSpec {
            path: "tests/test_ranges.py".into(),
            content: RANGES_TESTS.into(),
        }],
        "Added tests/test_ranges.py for clamp.",
    );
    t.fake.weak_model_fails = true;
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::tasks::{generate, validate, write_files};

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("psas-shop-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn la_fixture_a_une_taille_moyenne() {
        let files = shop_files();
        assert!((30..=50).contains(&files.len()), "{} fichiers", files.len());
        for dir in ["shopkit/", "tests/", "docs/"] {
            assert!(
                files.iter().filter(|f| f.path.starts_with(dir)).count() >= 5,
                "{dir}"
            );
        }
        assert!(files.iter().any(|f| f.path == "README.md"));
        let mut paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), files.len());
    }

    #[test]
    fn de_4_a_7_taches_avec_leur_nature() {
        let tasks = shop_tasks();
        assert!((4..=7).contains(&tasks.len()));
        assert!(tasks.iter().all(|t| t.suite == SUITE));
        assert!(tasks.iter().any(|t| t.kind == "mechanical"));
        assert!(tasks.iter().any(|t| t.kind == "reasoning"));
        assert_eq!(
            tasks.iter().find(|t| t.id == "shop-rename").unwrap().kind,
            "mechanical"
        );
    }

    #[test]
    fn chaque_tache_echoue_au_depart_et_passe_avec_la_solution() {
        for t in shop_tasks() {
            let d = tmp(&t.id);
            generate(&t, &d).unwrap();
            assert!(d.join("shopkit/tax.py").is_file());
            // lookup : la réponse manque ; les autres : l'état de départ ne passe pas.
            assert!(!validate(&t, &d, "").ok, "{} déjà valide au départ", t.id);
            write_files(&d, &t.fake.solution).unwrap();
            let v = validate(&t, &d, &t.fake.answer);
            assert!(v.ok, "{} : {:?}", t.id, v.failed);
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn le_depot_de_base_passe_ses_tests_et_le_bug_les_casse() {
        let python = std::process::Command::new("python")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !python {
            return;
        }
        let run = |dir: &std::path::Path| {
            std::process::Command::new("python")
                .args(["-m", "unittest", "discover", "-s", "tests", "-t", "."])
                .env("PYTHONDONTWRITEBYTECODE", "1")
                .current_dir(dir)
                .output()
                .unwrap()
        };
        let tasks = shop_tasks();
        let ok = tmp("base");
        generate(tasks.iter().find(|t| t.id == "shop-rename").unwrap(), &ok).unwrap();
        let out = run(&ok);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let bad = tmp("bug");
        generate(tasks.iter().find(|t| t.id == "shop-bug").unwrap(), &bad).unwrap();
        let out = run(&bad);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(
            err.contains("test_percent_rounds_half_up") && err.contains("test_total_rounds_vat"),
            "{err}"
        );
        let _ = std::fs::remove_dir_all(&ok);
        let _ = std::fs::remove_dir_all(&bad);
    }

    fn by_id(id: &str) -> Task {
        shop_tasks().into_iter().find(|t| t.id == id).unwrap()
    }

    fn python() -> bool {
        std::process::Command::new("python")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    #[test]
    fn classes_des_taches() {
        let class = |id: &str| by_id(id).class;
        assert_eq!(class("shop-rename"), "mechanical");
        assert_eq!(class("shop-bug"), "dev");
        assert_eq!(class("shop-lookup"), "question");
        assert_eq!(class("shop-review"), "review");
        assert_eq!(class("shop-tests"), "tests");
        assert_eq!(shop_tasks().len(), 7);
    }

    #[test]
    fn relecture_reussit_en_citant_fichier_et_fonction() {
        let t = by_id("shop-review");
        let d = tmp("review");
        generate(&t, &d).unwrap();
        assert!(d.join("changes.diff").is_file());
        // Bon fichier mais mauvaise fonction, ou mauvais fichier : échec.
        assert!(!validate(&t, &d, "Bug in shopkit/inventory.py, in add_stock.").ok);
        assert!(!validate(&t, &d, "Bug in shopkit/pricing.py, function line_total.").ok);
        assert!(validate(&t, &d, &t.fake.answer).ok);
        // Variante : la relecture est écrite dans REVIEW.md.
        std::fs::write(
            d.join("REVIEW.md"),
            "Faulty: Inventory.reserve in shopkit/inventory.py (off by one).",
        )
        .unwrap();
        assert!(validate(&t, &d, "See REVIEW.md").ok);
        // Corriger le code au lieu de relire : échec.
        let fixed = std::fs::read_to_string(d.join(REVIEW_FILE))
            .unwrap()
            .replace("quantity >= self", "quantity > self");
        std::fs::write(d.join(REVIEW_FILE), fixed).unwrap();
        assert!(!validate(&t, &d, &t.fake.answer).ok);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn tests_reussissent_seulement_si_ils_detectent_la_mutation() {
        let t = by_id("shop-tests");
        let d = tmp("tests-task");
        generate(&t, &d).unwrap();
        assert!(!validate(&t, &d, "").ok, "aucun test au départ");
        // Un « test » qui cite clamp sans rien vérifier.
        let weak = FileSpec {
            path: "tests/test_ranges.py".into(),
            content: "import unittest\nfrom shopkit.utils.ranges import clamp\n\n\nclass T(unittest.TestCase):\n    def test_runs(self):\n        clamp(1, 0, 2)\n\n\nif __name__ == \"__main__\":\n    unittest.main()\n".into(),
        };
        write_files(&d, std::slice::from_ref(&weak)).unwrap();
        let v = validate(&t, &d, "");
        if python() {
            assert!(!v.ok);
            assert!(v.failed.iter().any(|f| f.contains("mutation")), "{v:?}");
        }
        write_files(&d, &t.fake.solution).unwrap();
        let v = validate(&t, &d, "");
        assert!(v.ok, "{:?}", v.failed);
        // Le fichier muté est restauré après la vérification.
        let src = std::fs::read_to_string(d.join("shopkit/utils/ranges.py")).unwrap();
        assert_eq!(src, RANGES_PY);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn la_validation_distingue_une_mauvaise_solution() {
        let t = shop_tasks()
            .into_iter()
            .find(|t| t.id == "shop-rename")
            .unwrap();
        let d = tmp("partiel");
        generate(&t, &d).unwrap();
        // Renommage incomplet : seul tax.py est modifié.
        let partial: Vec<FileSpec> = t
            .fake
            .solution
            .iter()
            .filter(|f| f.path == "shopkit/tax.py")
            .cloned()
            .collect();
        write_files(&d, &partial).unwrap();
        assert!(!validate(&t, &d, "").ok);
        let _ = std::fs::remove_dir_all(&d);
    }
}
