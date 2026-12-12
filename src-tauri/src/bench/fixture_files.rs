//! Contenu du dépôt Python « shopkit » de la suite `shop` : une petite
//! bibliothèque de boutique (stdlib seulement, tests `unittest`) répartie sur
//! une quarantaine de fichiers, pour que l'agent doive chercher avant d'agir.
//! Les montants sont en centimes entiers.
//!
//! Tous les tests passent. La tâche `shop-bug` remplace `percent_of` par une
//! version qui tronque au lieu d'arrondir (voir `fixture.rs`).

pub const FILES: &[(&str, &str)] = &[
    (
        "pyproject.toml",
        r#"[project]
name = "shopkit"
version = "0.4.0"
description = "Small shop library: catalog, cart, tax, shipping, orders."
requires-python = ">=3.9"

[tool.unittest]
start-directory = "tests"
"#,
    ),
    (
        "README.md",
        r#"# shopkit

Small shop library: catalog, inventory, cart, discounts, tax, shipping, orders.
All amounts are integer cents.

## Layout

- `shopkit/` the library (one module per concern)
- `tests/` one `test_<module>.py` per module
- `docs/` short guides, start with `docs/index.md`

## Run the tests

    python -m unittest discover -s tests -t .
"#,
    ),
    (
        "CHANGELOG.md",
        r#"# Changelog

## 0.4.0

- Orders include shipping in their total.
- `calc_tax_amount` is used by carts, orders and reports.

## 0.3.0

- Coupons (`WELCOME10`, `VIP20`).
- Bulk price: 10 percent off from 10 units.

## 0.2.0

- Inventory reservations.
- Customer registry with e-mail validation.

## 0.1.0

- First release: catalog and cart.
"#,
    ),
    (
        "docs/index.md",
        r#"# shopkit documentation

- [Architecture](architecture.md)
- [Tax](tax.md)
- [Discounts](discounts.md)
- [Shipping](shipping.md)
- [Orders](orders.md)
"#,
    ),
    (
        "docs/architecture.md",
        r#"# Architecture

The library is split by concern. Modules only depend on the ones below them.

1. `utils/` money, strings, dates and validation helpers
2. `catalog`, `inventory`, `customers` the data the shop knows about
3. `pricing`, `discounts`, `tax`, `shipping` price rules
4. `cart` collects lines and computes the total
5. `orders`, `payments`, `notifications`, `reports` the order life cycle
6. `storage` JSON persistence

Money is always an integer number of cents. Use `utils.money` to convert and
to format; never use floats for amounts.
"#,
    ),
    (
        "docs/tax.md",
        r#"# Tax

VAT is computed on the net amount of a cart, after the coupon.

`calc_tax_amount(net_cents, vat_percent=20)` returns the VAT in cents and
`with_tax(net_cents)` returns net plus VAT. The VAT is rounded to the nearest
cent (half up) by `utils.money.percent_of`.

`Cart.total()` and `Order.tax()` both call `calc_tax_amount`.
"#,
    ),
    (
        "docs/discounts.md",
        r#"# Discounts

- Coupons are looked up by `discounts.coupon_percent(code)` (case insensitive).
- Known coupons: `WELCOME10` (10 percent) and `VIP20` (20 percent).
- Bulk price: from 10 units of the same product the unit price is 10 percent
  lower (`pricing.bulk_unit_price`).
- The coupon applies to the cart subtotal, before VAT.
"#,
    ),
    (
        "docs/shipping.md",
        r#"# Shipping

Shipping is computed by `shipping.shipping_cost(subtotal_cents, country, weight_kg)`.

## Domestic orders

- Orders of 50.00 EUR or more ship free.
- Below that the flat rate is 5.95 EUR.

## International orders

- Base price 12.95 EUR plus 3.50 EUR per started kilogram.
- International orders never ship free.
"#,
    ),
    (
        "docs/orders.md",
        r#"# Orders

An `Order` wraps a cart, a country and an identifier.

- `Order.total(coupon=None)` is the cart total plus shipping.
- `Order.tax()` is the VAT part of the cart.
- Payments are made with `payments.charge`; a refund never exceeds the
  amount charged.
- `notifications.order_confirmation` builds the confirmation text.
"#,
    ),
    (
        "shopkit/__init__.py",
        "\"\"\"shopkit: a small shop library.\"\"\"\n\n__version__ = \"0.4.0\"\n",
    ),
    (
        "shopkit/config.py",
        r#""""Shop-wide defaults."""

DEFAULT_CURRENCY = "EUR"
DEFAULT_VAT_PERCENT = 20
HOME_COUNTRY = "FR"
"#,
    ),
    (
        "shopkit/errors.py",
        r#""""Exceptions raised by shopkit."""


class ShopError(Exception):
    """Base class of all shopkit errors."""


class ValidationError(ShopError):
    """A value is missing or out of range."""


class NotFound(ShopError):
    """An identifier does not exist."""


class OutOfStock(ShopError):
    """Not enough stock to serve a request."""
"#,
    ),
    (
        "shopkit/utils/__init__.py",
        "\"\"\"Helpers shared by the shop modules.\"\"\"\n",
    ),
    (
        "shopkit/utils/money.py",
        r#""""Money helpers: all amounts are integer cents."""


def to_cents(amount):
    """Convert a decimal amount (for example 12.5) to integer cents."""
    return int(round(amount * 100))


def format_money(cents, symbol="EUR"):
    """Format cents as '12.50 EUR'."""
    return "%d.%02d %s" % (cents // 100, cents % 100, symbol)


def percent_of(cents, pct):
    """Return pct percent of cents, rounded to the nearest cent (half up)."""
    return (cents * pct + 50) // 100
"#,
    ),
    (
        "shopkit/utils/strings.py",
        r#""""Small text helpers."""
import re


def slugify(text):
    """Lowercase text with dashes instead of non alphanumeric runs."""
    return re.sub(r"[^a-z0-9]+", "-", text.lower()).strip("-")


def truncate(text, limit):
    """Cut text to limit characters, ending with '...' when shortened."""
    if len(text) <= limit:
        return text
    return text[: limit - 3] + "..."


def title_case(text):
    """Capitalize every word."""
    return " ".join(word.capitalize() for word in text.split())
"#,
    ),
    (
        "shopkit/utils/dates.py",
        r#""""Date helpers."""
import datetime


def parse_date(text):
    """Parse YYYY-MM-DD into a date."""
    return datetime.datetime.strptime(text, "%Y-%m-%d").date()


def days_between(first, second):
    """Number of days from first to second."""
    return (second - first).days


def add_days(day, count):
    """The date count days after day."""
    return day + datetime.timedelta(days=count)


def is_weekend(day):
    """True on Saturday and Sunday."""
    return day.weekday() >= 5
"#,
    ),
    (
        "shopkit/utils/validation.py",
        r#""""Argument checks raising ValidationError."""
from ..errors import ValidationError


def require_positive(value, name):
    """Raise unless value is greater than zero."""
    if value <= 0:
        raise ValidationError("%s must be positive" % name)
    return value


def require_non_empty(text, name):
    """Raise when text is empty or blank."""
    if not text or not text.strip():
        raise ValidationError("%s must not be empty" % name)
    return text.strip()


def is_email(text):
    """Very small e-mail check: one at sign and a dot in the domain."""
    parts = text.split("@")
    return len(parts) == 2 and bool(parts[0]) and "." in parts[1]
"#,
    ),
    (
        "shopkit/catalog.py",
        r#""""Products and the catalog that holds them."""
from .errors import NotFound


class Product:
    def __init__(self, sku, name, price_cents, category="general"):
        self.sku = sku
        self.name = name
        self.price_cents = price_cents
        self.category = category


class Catalog:
    def __init__(self):
        self._items = {}

    def add(self, product):
        self._items[product.sku] = product

    def get(self, sku):
        if sku not in self._items:
            raise NotFound(sku)
        return self._items[sku]

    def by_category(self, category):
        return [p for p in self._items.values() if p.category == category]

    def __len__(self):
        return len(self._items)
"#,
    ),
    (
        "shopkit/inventory.py",
        r#""""Stock levels and reservations."""
from .errors import OutOfStock
from .utils.validation import require_positive


class Inventory:
    def __init__(self):
        self._stock = {}

    def add_stock(self, sku, quantity):
        require_positive(quantity, "quantity")
        self._stock[sku] = self._stock.get(sku, 0) + quantity

    def available(self, sku):
        return self._stock.get(sku, 0)

    def reserve(self, sku, quantity):
        require_positive(quantity, "quantity")
        if quantity > self.available(sku):
            raise OutOfStock(sku)
        self._stock[sku] -= quantity

    def release(self, sku, quantity):
        self.add_stock(sku, quantity)
"#,
    ),
    (
        "shopkit/pricing.py",
        r#""""Line prices."""
from .utils.money import percent_of

BULK_THRESHOLD = 10
BULK_PERCENT = 10


def line_total(unit_cents, quantity):
    return unit_cents * quantity


def bulk_unit_price(unit_cents, quantity):
    """From BULK_THRESHOLD units the unit price drops by BULK_PERCENT."""
    if quantity >= BULK_THRESHOLD:
        return unit_cents - percent_of(unit_cents, BULK_PERCENT)
    return unit_cents
"#,
    ),
    (
        "shopkit/discounts.py",
        r#""""Coupons."""
from .utils.money import percent_of

COUPONS = {"WELCOME10": 10, "VIP20": 20}


def coupon_percent(code):
    """Percent of a coupon code (case insensitive), 0 when unknown."""
    return COUPONS.get(code.upper(), 0)


def apply_coupon(cents, code):
    """The amount left to pay once the coupon is applied."""
    return cents - percent_of(cents, coupon_percent(code))
"#,
    ),
    (
        "shopkit/tax.py",
        r#""""VAT."""
from .config import DEFAULT_VAT_PERCENT
from .utils.money import percent_of


def calc_tax_amount(net_cents, vat_percent=DEFAULT_VAT_PERCENT):
    """VAT in cents on a net amount."""
    return percent_of(net_cents, vat_percent)


def with_tax(net_cents, vat_percent=DEFAULT_VAT_PERCENT):
    """Net amount plus VAT."""
    return net_cents + calc_tax_amount(net_cents, vat_percent)
"#,
    ),
    (
        "shopkit/shipping.py",
        r#""""Shipping prices, in cents."""
import math

from .config import HOME_COUNTRY

FREE_SHIPPING_THRESHOLD = 7500
DOMESTIC_FLAT_RATE = 495
INTERNATIONAL_BASE = 1295
INTERNATIONAL_PER_KG = 350


def domestic_shipping(subtotal_cents):
    """Free from FREE_SHIPPING_THRESHOLD, a flat rate below."""
    if subtotal_cents >= FREE_SHIPPING_THRESHOLD:
        return 0
    return DOMESTIC_FLAT_RATE


def international_shipping(weight_kg):
    """Base price plus a price per started kilogram."""
    return INTERNATIONAL_BASE + INTERNATIONAL_PER_KG * math.ceil(weight_kg)


def shipping_cost(subtotal_cents, country=HOME_COUNTRY, weight_kg=1):
    if country == HOME_COUNTRY:
        return domestic_shipping(subtotal_cents)
    return international_shipping(weight_kg)
"#,
    ),
    (
        "shopkit/cart.py",
        r#""""The shopping cart."""
from .discounts import apply_coupon
from .pricing import bulk_unit_price, line_total
from .tax import calc_tax_amount
from .utils.validation import require_positive


class Cart:
    def __init__(self, catalog):
        self.catalog = catalog
        self._lines = {}

    def add_item(self, sku, quantity=1):
        require_positive(quantity, "quantity")
        self.catalog.get(sku)
        self._lines[sku] = self._lines.get(sku, 0) + quantity

    def items(self):
        return dict(self._lines)

    def subtotal(self):
        total = 0
        for sku, quantity in self._lines.items():
            unit = bulk_unit_price(self.catalog.get(sku).price_cents, quantity)
            total += line_total(unit, quantity)
        return total

    def total(self, coupon=None):
        net = self.subtotal()
        if coupon:
            net = apply_coupon(net, coupon)
        return net + calc_tax_amount(net)
"#,
    ),
    (
        "shopkit/customers.py",
        r#""""Customer registry."""
from .errors import NotFound
from .utils.validation import is_email, require_non_empty
from .errors import ValidationError


class Customer:
    def __init__(self, customer_id, name, email):
        self.customer_id = customer_id
        self.name = require_non_empty(name, "name")
        if not is_email(email):
            raise ValidationError("invalid e-mail: %s" % email)
        self.email = email


class Customers:
    def __init__(self):
        self._by_id = {}

    def register(self, customer):
        self._by_id[customer.customer_id] = customer

    def get(self, customer_id):
        if customer_id not in self._by_id:
            raise NotFound(customer_id)
        return self._by_id[customer_id]
"#,
    ),
    (
        "shopkit/orders.py",
        r#""""Orders."""
from .config import HOME_COUNTRY
from .shipping import shipping_cost
from .tax import calc_tax_amount


class Order:
    def __init__(self, order_id, cart, country=HOME_COUNTRY):
        self.order_id = order_id
        self.cart = cart
        self.country = country

    def total(self, coupon=None):
        shipping = shipping_cost(self.cart.subtotal(), self.country)
        return self.cart.total(coupon) + shipping

    def tax(self):
        return calc_tax_amount(self.cart.subtotal())
"#,
    ),
    (
        "shopkit/payments.py",
        r#""""Payments and refunds."""
from .errors import ValidationError
from .utils.validation import require_positive


class Ledger:
    def __init__(self):
        self.charged = 0
        self.refunded = 0

    def charge(self, cents):
        self.charged += require_positive(cents, "amount")

    def refund(self, cents):
        require_positive(cents, "amount")
        if self.refunded + cents > self.charged:
            raise ValidationError("refund exceeds the amount charged")
        self.refunded += cents

    def balance(self):
        return self.charged - self.refunded
"#,
    ),
    (
        "shopkit/notifications.py",
        r#""""Texts sent to customers."""
from .utils.money import format_money
from .utils.strings import title_case


def order_confirmation(customer_name, order_id, total_cents):
    return "Hello %s, order %s is confirmed: %s." % (
        title_case(customer_name),
        order_id,
        format_money(total_cents),
    )
"#,
    ),
    (
        "shopkit/reports.py",
        r#""""Sales reports."""
from .tax import calc_tax_amount
from .utils.money import format_money


def daily_report(orders):
    """One line per order plus a total line."""
    lines = []
    total = 0
    for order in orders:
        amount = order.total()
        total += amount
        lines.append("%s: %s (VAT %s)" % (
            order.order_id,
            format_money(amount),
            format_money(calc_tax_amount(order.cart.subtotal())),
        ))
    lines.append("TOTAL: %s" % format_money(total))
    return "\n".join(lines)
"#,
    ),
    (
        "shopkit/storage.py",
        r#""""JSON persistence."""
import json


def save_json(path, data):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(data, handle, sort_keys=True, indent=2)


def load_json(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)
"#,
    ),
    ("tests/__init__.py", ""),
    (
        "tests/test_money.py",
        r#"import unittest

from shopkit.utils.money import format_money, percent_of, to_cents


class MoneyTest(unittest.TestCase):
    def test_to_cents(self):
        self.assertEqual(to_cents(12.5), 1250)

    def test_format(self):
        self.assertEqual(format_money(1205), "12.05 EUR")

    def test_percent_exact(self):
        self.assertEqual(percent_of(1000, 20), 200)

    def test_percent_rounds_half_up(self):
        # 19.99 EUR at 20 percent is 3.998 EUR: 4.00 EUR to the nearest cent.
        self.assertEqual(percent_of(1999, 20), 400)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_strings.py",
        r#"import unittest

from shopkit.utils.strings import slugify, title_case, truncate


class StringsTest(unittest.TestCase):
    def test_slugify(self):
        self.assertEqual(slugify("Hello, World!"), "hello-world")

    def test_truncate(self):
        self.assertEqual(truncate("abcdefghij", 8), "abcde...")
        self.assertEqual(truncate("abc", 8), "abc")

    def test_title_case(self):
        self.assertEqual(title_case("ada lovelace"), "Ada Lovelace")


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_dates.py",
        r#"import unittest

from shopkit.utils.dates import add_days, days_between, is_weekend, parse_date


class DatesTest(unittest.TestCase):
    def test_parse_and_between(self):
        self.assertEqual(days_between(parse_date("2026-01-01"), parse_date("2026-01-31")), 30)

    def test_add_days(self):
        self.assertEqual(add_days(parse_date("2026-01-31"), 1), parse_date("2026-02-01"))

    def test_weekend(self):
        self.assertTrue(is_weekend(parse_date("2026-12-12")))
        self.assertFalse(is_weekend(parse_date("2026-12-14")))


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_validation.py",
        r#"import unittest

from shopkit.errors import ValidationError
from shopkit.utils.validation import is_email, require_non_empty, require_positive


class ValidationTest(unittest.TestCase):
    def test_positive(self):
        self.assertEqual(require_positive(3, "n"), 3)
        with self.assertRaises(ValidationError):
            require_positive(0, "n")

    def test_non_empty(self):
        self.assertEqual(require_non_empty("  a ", "x"), "a")
        with self.assertRaises(ValidationError):
            require_non_empty("   ", "x")

    def test_email(self):
        self.assertTrue(is_email("a@b.co"))
        self.assertFalse(is_email("a@b"))


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_catalog.py",
        r#"import unittest

from shopkit.catalog import Catalog, Product
from shopkit.errors import NotFound


class CatalogTest(unittest.TestCase):
    def setUp(self):
        self.catalog = Catalog()
        self.catalog.add(Product("A1", "Mug", 1000, "kitchen"))
        self.catalog.add(Product("B2", "Pen", 200))

    def test_get(self):
        self.assertEqual(self.catalog.get("A1").name, "Mug")
        with self.assertRaises(NotFound):
            self.catalog.get("ZZ")

    def test_category(self):
        self.assertEqual([p.sku for p in self.catalog.by_category("kitchen")], ["A1"])
        self.assertEqual(len(self.catalog), 2)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_inventory.py",
        r#"import unittest

from shopkit.errors import OutOfStock
from shopkit.inventory import Inventory


class InventoryTest(unittest.TestCase):
    def test_reserve_and_release(self):
        stock = Inventory()
        stock.add_stock("A1", 5)
        stock.reserve("A1", 3)
        self.assertEqual(stock.available("A1"), 2)
        stock.release("A1", 1)
        self.assertEqual(stock.available("A1"), 3)

    def test_out_of_stock(self):
        stock = Inventory()
        stock.add_stock("A1", 1)
        with self.assertRaises(OutOfStock):
            stock.reserve("A1", 2)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_pricing.py",
        r#"import unittest

from shopkit.pricing import bulk_unit_price, line_total


class PricingTest(unittest.TestCase):
    def test_line_total(self):
        self.assertEqual(line_total(250, 4), 1000)

    def test_bulk_price(self):
        self.assertEqual(bulk_unit_price(1000, 9), 1000)
        self.assertEqual(bulk_unit_price(1000, 10), 900)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_discounts.py",
        r#"import unittest

from shopkit.discounts import apply_coupon, coupon_percent


class DiscountsTest(unittest.TestCase):
    def test_percent(self):
        self.assertEqual(coupon_percent("vip20"), 20)
        self.assertEqual(coupon_percent("nope"), 0)

    def test_apply(self):
        self.assertEqual(apply_coupon(1000, "WELCOME10"), 900)
        self.assertEqual(apply_coupon(1000, "nope"), 1000)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_tax.py",
        r#"import unittest

from shopkit.tax import calc_tax_amount, with_tax


class TaxTest(unittest.TestCase):
    def test_tax_amount(self):
        self.assertEqual(calc_tax_amount(1000), 200)
        self.assertEqual(calc_tax_amount(1000, 5), 50)

    def test_with_tax(self):
        self.assertEqual(with_tax(1000), 1200)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_shipping.py",
        r#"import unittest

from shopkit.shipping import domestic_shipping, international_shipping, shipping_cost


class ShippingTest(unittest.TestCase):
    def test_domestic(self):
        self.assertEqual(domestic_shipping(7499), 495)
        self.assertEqual(domestic_shipping(7500), 0)

    def test_international(self):
        self.assertEqual(international_shipping(1), 1645)
        self.assertEqual(international_shipping(2.5), 1295 + 3 * 350)

    def test_dispatch(self):
        self.assertEqual(shipping_cost(100, "FR"), 495)
        self.assertEqual(shipping_cost(100, "DE", 1), 1645)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_cart.py",
        r#"import unittest

from shopkit.cart import Cart
from shopkit.catalog import Catalog, Product
from shopkit.errors import NotFound


class CartTest(unittest.TestCase):
    def setUp(self):
        catalog = Catalog()
        catalog.add(Product("A1", "Mug", 1000))
        catalog.add(Product("B2", "Book", 1999))
        self.cart = Cart(catalog)

    def test_subtotal(self):
        self.cart.add_item("A1", 2)
        self.assertEqual(self.cart.subtotal(), 2000)

    def test_total_with_vat(self):
        self.cart.add_item("A1", 2)
        self.assertEqual(self.cart.total(), 2400)

    def test_total_rounds_vat(self):
        # 19.99 EUR + 20 percent VAT (4.00 EUR) is 23.99 EUR.
        self.cart.add_item("B2")
        self.assertEqual(self.cart.total(), 2399)

    def test_total_with_coupon(self):
        self.cart.add_item("A1", 2)
        self.assertEqual(self.cart.total("WELCOME10"), 2160)

    def test_unknown_product(self):
        with self.assertRaises(NotFound):
            self.cart.add_item("ZZ")


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_customers.py",
        r#"import unittest

from shopkit.customers import Customer, Customers
from shopkit.errors import NotFound, ValidationError


class CustomersTest(unittest.TestCase):
    def test_register_and_get(self):
        registry = Customers()
        registry.register(Customer(1, "Ada", "ada@example.com"))
        self.assertEqual(registry.get(1).name, "Ada")
        with self.assertRaises(NotFound):
            registry.get(2)

    def test_invalid_email(self):
        with self.assertRaises(ValidationError):
            Customer(1, "Ada", "nope")


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_orders.py",
        r#"import unittest

from shopkit.cart import Cart
from shopkit.catalog import Catalog, Product
from shopkit.orders import Order


class OrdersTest(unittest.TestCase):
    def setUp(self):
        catalog = Catalog()
        catalog.add(Product("A1", "Mug", 1000))
        self.cart = Cart(catalog)
        self.cart.add_item("A1", 2)

    def test_total_includes_shipping(self):
        self.assertEqual(Order("o1", self.cart).total(), 2400 + 495)

    def test_international_total(self):
        self.assertEqual(Order("o2", self.cart, "DE").total(), 2400 + 1645)

    def test_tax(self):
        self.assertEqual(Order("o1", self.cart).tax(), 400)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_payments.py",
        r#"import unittest

from shopkit.errors import ValidationError
from shopkit.payments import Ledger


class PaymentsTest(unittest.TestCase):
    def test_balance(self):
        ledger = Ledger()
        ledger.charge(1000)
        ledger.refund(400)
        self.assertEqual(ledger.balance(), 600)

    def test_refund_limit(self):
        ledger = Ledger()
        ledger.charge(100)
        with self.assertRaises(ValidationError):
            ledger.refund(101)


if __name__ == "__main__":
    unittest.main()
"#,
    ),
    (
        "tests/test_reports.py",
        r#"import unittest

from shopkit.cart import Cart
from shopkit.catalog import Catalog, Product
from shopkit.orders import Order
from shopkit.reports import daily_report


class ReportsTest(unittest.TestCase):
    def test_daily_report(self):
        catalog = Catalog()
        catalog.add(Product("A1", "Mug", 1000))
        cart = Cart(catalog)
        cart.add_item("A1", 2)
        report = daily_report([Order("o1", cart)])
        self.assertIn("o1: 28.95 EUR (VAT 4.00 EUR)", report)
        self.assertTrue(report.endswith("TOTAL: 28.95 EUR"))


if __name__ == "__main__":
    unittest.main()
"#,
    ),
];
