//! The Calculator: its arithmetic (what the display shows for a formula
//! or a run of keys), its keys' places, and its window.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::decimal::{CalcError, Dec};
use super::engine::HISTORY;
use super::*;
use crate::win32::apps::tests::context;

const ZERO_DIVIDE: &str = "Cannot divide by zero";
const OVERFLOW: &str = "Overflow";
const INVALID: &str = "Invalid input";

fn worked(text: &str, angle: Angle, answer: Dec) -> String {
    match expr::evaluate(text, angle, answer) {
        Ok(value) => value.display(),
        Err(error) => error.message().to_string(),
    }
}

/// What the scientific view shows for a formula, in degrees.
fn sci(text: &str) -> String {
    worked(text, Angle::Degrees, Dec::ZERO)
}

fn rad(text: &str) -> String {
    worked(text, Angle::Radians, Dec::ZERO)
}

/// Press keys named by their labels (and `*`, `/`, `-`, `bs`, `sq`,
/// `rt`, `neg`, `M-` for the ones a keyboard has no letter for); a
/// number is typed digit by digit.
fn pressing(calculator: &mut Calculator, keys: &str) {
    for token in keys.split_whitespace() {
        let label = match token {
            "*" => "×",
            "/" => "÷",
            "-" => "−",
            "bs" => "←",
            "sq" => "x²",
            "rt" => "√",
            "neg" => "±",
            "M-" => "M−",
            other => other,
        };
        let button = MEMORY.iter().chain(STANDARD.iter().flatten()).chain(SCIENTIFIC.iter().flatten()).find(|button| button.label == label);
        match button {
            Some(button) => calculator.press(button.key),
            None => {
                for character in token.chars() {
                    calculator.press(match character {
                        '.' => Key::Point,
                        digit => Key::Digit(digit.to_digit(10).unwrap_or_else(|| panic!("no key {token}")) as u8),
                    });
                }
            }
        }
    }
}

/// What the display shows after `keys` in `view`.
fn keyed(view: View, keys: &str) -> String {
    let mut calculator = Calculator::new(view);
    pressing(&mut calculator, keys);
    calculator.display()
}

fn standard(keys: &str) -> String {
    keyed(View::Standard, keys)
}

fn scientific(keys: &str) -> String {
    keyed(View::Scientific, keys)
}

// ── Numbers ──────────────────────────────────────────────────────────────

#[test]
fn a_number_is_read_and_shown_as_typed() {
    for (typed, shown) in [
        ("0", "0"),
        ("1", "1"),
        ("-1", "-1"),
        ("0.5", "0.5"),
        (".5", "0.5"),
        ("5.", "5"),
        ("007", "7"),
        ("123.456", "123.456"),
        ("-0.25", "-0.25"),
        ("1000000", "1000000"),
        ("1.50", "1.5"),
        ("-0", "0"),
        ("9999999999999999", "9999999999999999"),
        ("10000000000000000", "1e16"),
        ("1e16", "1e16"),
        ("1.5e20", "1.5e20"),
        ("0.000000001", "0.000000001"),
        ("0.0000000001", "1e-10"),
        ("2.5e-12", "2.5e-12"),
        ("1E3", "1000"),
        ("+4", "4"),
        ("\u{2212}4", "-4"),
        (" 12 ", "12"),
    ] {
        assert_eq!(Dec::parse(typed).map(|number| number.display()), Some(shown.to_string()), "{typed}");
    }
    for junk in ["", "-", ".", "1.2.3", "abc", "1e", "--1", "1,5", "0x10", "e5"] {
        assert_eq!(Dec::parse(junk), None, "{junk:?}");
    }
}

#[test]
fn the_display_rounds_halves_away_from_zero_to_sixteen_digits() {
    for (number, shown) in [
        ("0.12345678901234565", "0.1234567890123457"),
        ("-0.12345678901234565", "-0.1234567890123457"),
        ("0.12345678901234564", "0.1234567890123456"),
        ("1.00000000000000005", "1"),
        ("0.99999999999999995", "1"),
        ("0.99999999999999994", "0.9999999999999999"),
        ("123456789012345678", "1.234567890123457e17"),
    ] {
        assert_eq!(Dec::parse(number).unwrap().display(), shown, "{number}");
    }
    let digits = |number: &str, keep: u32| Dec::parse(number).unwrap().shown(keep);
    assert_eq!(digits("2.5", 1), "3");
    assert_eq!(digits("-2.5", 1), "-3");
    assert_eq!(digits("0.45", 1), "0.5");
    assert_eq!(digits("0.44", 1), "0.4");
    assert_eq!(digits("999.96", 4), "1000");
    assert_eq!(digits("1234.5", 4), "1235");
    assert_eq!(digits("1234.4", 4), "1234");
    // Nineteen digits are kept: the twentieth is rounded away as it is read.
    assert_eq!(Dec::parse("1.2345678901234567895"), Dec::parse("1.234567890123456790"));
    assert_eq!(sci("1e18+1-1e18"), "1");
    assert_eq!(sci("1e19+1-1e19"), "0", "twenty digits: the 1 is past what is kept");
}

// ── The scientific view's formulas ───────────────────────────────────────

#[test]
fn decimal_fractions_are_exact() {
    for (formula, shown) in [
        ("0.1+0.2", "0.3"),
        ("0.1+0.7", "0.8"),
        ("0.3-0.1", "0.2"),
        ("1-0.9", "0.1"),
        ("3*0.1", "0.3"),
        ("0.1*0.1", "0.01"),
        ("1.1*1.1", "1.21"),
        ("100*1.15", "115"),
        ("4.35*100", "435"),
        ("1.005*1000", "1005"),
        ("0.07*100", "7"),
        ("0.5+0.5", "1"),
        ("10/4", "2.5"),
        ("1/8", "0.125"),
        ("1/3", "0.3333333333333333"),
        ("2/3", "0.6666666666666667"),
        ("-2/3", "-0.6666666666666667"),
        ("1/6", "0.1666666666666667"),
        ("1/7", "0.1428571428571429"),
        ("5/9", "0.5555555555555556"),
        ("1/3*3", "1"),
        ("1/3+1/3+1/3", "1"),
        ("9999999999999999+1", "1e16"),
        ("12345678*87654321", "1082152022374638"),
        ("123456789*1000000000", "1.23456789e17"),
        ("1e16/3", "3333333333333333"),
        ("1e17/3", "3.333333333333333e16"),
        ("1/1e9", "0.000000001"),
        ("1/1e10", "1e-10"),
        ("0.000001*0.000001", "1e-12"),
        ("1.5e-7*1", "0.00000015"),
        ("1.5e3+1", "1501"),
        ("0-0", "0"),
        ("5-5", "0"),
        ("-5+5", "0"),
    ] {
        assert_eq!(sci(formula), shown, "{formula}");
    }
    // A tenth added again and again, and tenths of whole numbers.
    let tenths = |n: i64| if n % 10 == 0 { format!("{}", n / 10) } else { format!("{}.{}", n / 10, n % 10) };
    let mut sum = String::from("0");
    for n in 1..=60 {
        sum.push_str("+0.1");
        assert_eq!(sci(&sum), tenths(n), "{sum}");
        assert_eq!(sci(&format!("{n}*0.1")), tenths(n));
        assert_eq!(sci(&format!("{n}/10")), tenths(n));
    }
}

#[test]
fn whole_numbers_add_subtract_and_multiply_as_whole_numbers() {
    for a in -12i64..=12 {
        for b in -12i64..=12 {
            assert_eq!(sci(&format!("({a})+({b})")), (a + b).to_string());
            assert_eq!(sci(&format!("({a})-({b})")), (a - b).to_string());
            assert_eq!(sci(&format!("({a})*({b})")), (a * b).to_string());
        }
    }
    // A quotient times its divisor is the dividend again on the display.
    for a in 1..=30 {
        for b in 1..=30 {
            assert_eq!(sci(&format!("{a}/{b}*{b}")), a.to_string(), "{a}/{b}*{b}");
        }
    }
}

#[test]
fn a_formula_is_worked_out_with_the_usual_precedence() {
    for (formula, shown) in [
        ("2+3*4", "14"),
        ("2+3×4", "14"),
        ("(2+3)*4", "20"),
        ("2*3+4", "10"),
        ("10-4-3", "3"),
        ("100/10/2", "5"),
        ("100÷10÷2", "5"),
        ("2+3*4^2", "50"),
        ("1+2*3-4/2", "5"),
        ("2^3^2", "512"),
        ("(2^3)^2", "64"),
        ("-2^2", "-4"),
        ("(-2)^2", "4"),
        ("(-2)^3", "-8"),
        ("2^-1", "0.5"),
        ("2^-2*8", "2"),
        ("2*-3", "-6"),
        ("2--3", "5"),
        ("2−3", "-1"),
        ("--2", "2"),
        ("+2", "2"),
        ("3!", "6"),
        ("0!", "1"),
        ("5!", "120"),
        ("3!^2", "36"),
        ("2^3!", "64"),
        ("-3!", "-6"),
        ("3!!", "720"),
        ("50%", "0.5"),
        ("200*10%", "20"),
        ("2(3+4)", "14"),
        ("(1+2)(3+4)", "21"),
        ("2sqrt(16)", "8"),
        ("2π", "6.283185307179586"),
        ("2pi", "6.283185307179586"),
        ("2e", "5.43656365691809"),
        ("((2+3", "5"),
        ("2*(3+(4*5", "46"),
        ("sin(30", "0.5"),
        ("sqrt 16", "4"),
        ("sqrt(16)+1", "5"),
        ("√9", "3"),
        ("√(9)*2", "6"),
        ("abs(-5)", "5"),
        ("abs(-5)+1", "6"),
        ("abs(3-10)", "7"),
        ("sin 30", "0.5"),
        ("sin -30", "-0.5"),
        ("sin(30)^2", "0.25"),
        ("2sin(30)", "1"),
        ("SIN(30)", "0.5"),
        (" 2 + 2 ", "4"),
        ("π", "3.141592653589793"),
        ("e", "2.718281828459045"),
        ("e^2", "7.38905609893065"),
    ] {
        assert_eq!(sci(formula), shown, "{formula}");
    }
    assert_eq!(worked("Ans*2", Angle::Degrees, Dec::from_int(21)), "42");
    assert_eq!(worked("ans+1", Angle::Degrees, Dec::from_int(21)), "22");
    assert_eq!(worked("2Ans", Angle::Degrees, Dec::from_int(21)), "42");
    for nonsense in ["", "2+", "*2", "()", "2)", "abc", "2..3", "sin", "2+*3", "(", "!", "2^", "#"] {
        assert_eq!(sci(nonsense), INVALID, "{nonsense:?}");
    }
}

#[test]
fn powers_roots_and_factorials() {
    for (formula, shown) in [
        ("2^10", "1024"),
        ("10^15", "1000000000000000"),
        ("10^16", "1e16"),
        ("10^-3", "0.001"),
        ("1.5^2", "2.25"),
        ("0.1^3", "0.001"),
        ("(-3)^3", "-27"),
        ("5^0", "1"),
        ("0^0", "1"),
        ("0^5", "0"),
        ("2^0.5", "1.414213562373095"),
        ("4^0.5", "2"),
        ("8^(1/3)", "2"),
        ("27^(1/3)", "3"),
        ("sqrt(2)", "1.414213562373095"),
        ("sqrt(16)", "4"),
        ("sqrt(0.25)", "0.5"),
        ("sqrt(0)", "0"),
        ("sqrt(1e100)", "1e50"),
        ("sqrt(2)^2", "2"),
        ("sqrt(3)", "1.732050807568877"),
        ("10!", "3628800"),
        ("20!", "2.43290200817664e18"),
        ("170!", "7.257415615307999e306"),
        ("10^9999", "1e9999"),
    ] {
        assert_eq!(sci(formula), shown, "{formula}");
    }
    let mut factorial = 1u64;
    for n in 0..=18u64 {
        factorial *= n.max(1);
        assert_eq!(sci(&format!("{n}!")), factorial.to_string(), "{n}!");
    }
    for n in 0..=53 {
        assert_eq!(sci(&format!("2^{n}")), (1u64 << n).to_string(), "2^{n}");
    }
    for n in 1..=50 {
        assert_eq!(sci(&format!("sqrt({n})^2")), n.to_string(), "sqrt({n})^2");
        assert_eq!(sci(&format!("sqrt({})", n * n)), n.to_string());
    }
}

#[test]
fn logarithms_and_the_exponential() {
    for (formula, shown) in [
        ("exp(0)", "1"),
        ("exp(1)", "2.718281828459045"),
        ("exp(10)", "22026.46579480672"),
        ("exp(-1)", "0.3678794411714423"),
        ("ln(1)", "0"),
        ("ln(e)", "1"),
        ("ln(2)", "0.6931471805599453"),
        ("ln(10)", "2.302585092994046"),
        ("ln(0.5)", "-0.6931471805599453"),
        ("log(1)", "0"),
        ("log(10)", "1"),
        ("log(1000)", "3"),
        ("log(0.001)", "-3"),
        ("log(2)", "0.3010299956639812"),
        ("log(1e100)", "100"),
        ("exp(-30000)", "0"),
    ] {
        assert_eq!(sci(formula), shown, "{formula}");
    }
    for x in 1..=20 {
        assert_eq!(sci(&format!("exp(ln({x}))")), x.to_string(), "exp(ln({x}))");
        assert_eq!(sci(&format!("ln(exp({x}))")), x.to_string(), "ln(exp({x}))");
        assert_eq!(sci(&format!("log(10^{x})")), x.to_string());
    }
}

#[test]
fn angles_in_degrees_and_in_radians() {
    for (formula, shown) in [
        ("sin(0)", "0"),
        ("sin(30)", "0.5"),
        ("sin(90)", "1"),
        ("sin(150)", "0.5"),
        ("sin(180)", "0"),
        ("sin(210)", "-0.5"),
        ("sin(270)", "-1"),
        ("sin(360)", "0"),
        ("sin(390)", "0.5"),
        ("sin(-30)", "-0.5"),
        ("sin(-90)", "-1"),
        ("sin(3600030)", "0.5"),
        ("sin(45)", "0.7071067811865475"),
        ("sin(1)", "0.01745240643728351"),
        ("cos(0)", "1"),
        ("cos(60)", "0.5"),
        ("cos(90)", "0"),
        ("cos(120)", "-0.5"),
        ("cos(180)", "-1"),
        ("cos(270)", "0"),
        ("cos(300)", "0.5"),
        ("cos(-60)", "0.5"),
        ("cos(1)", "0.9998476951563912"),
        ("tan(0)", "0"),
        ("tan(45)", "1"),
        ("tan(135)", "-1"),
        ("tan(-45)", "-1"),
        ("tan(180)", "0"),
        ("tan(30)", "0.5773502691896258"),
        ("tan(90)", INVALID),
        ("tan(270)", INVALID),
        ("asin(0)", "0"),
        ("asin(0.5)", "30"),
        ("asin(1)", "90"),
        ("asin(-1)", "-90"),
        ("acos(1)", "0"),
        ("acos(0.5)", "60"),
        ("acos(0)", "90"),
        ("acos(-1)", "180"),
        ("atan(0)", "0"),
        ("atan(1)", "45"),
        ("atan(-1)", "-45"),
        ("asin(2)", INVALID),
        ("acos(-1.5)", INVALID),
    ] {
        assert_eq!(sci(formula), shown, "{formula}");
    }
    for (formula, shown) in [
        ("sin(0)", "0"),
        ("sin(π)", "0"),
        ("sin(π/2)", "1"),
        ("sin(2π)", "0"),
        ("sin(3π)", "0"),
        ("cos(100π)", "1"),
        ("cos(π)", "-1"),
        ("cos(π/2)", "0"),
        ("cos(0)", "1"),
        ("tan(π/4)", "1"),
        ("tan(π/2)", INVALID),
        ("sin(1)", "0.8414709848078965"),
        ("cos(1)", "0.5403023058681397"),
        ("tan(1)", "1.557407724654902"),
        ("sin(-1)", "-0.8414709848078965"),
        ("asin(1)*2", "3.141592653589793"),
        ("atan(1)*4", "3.141592653589793"),
        ("acos(-1)", "3.141592653589793"),
    ] {
        assert_eq!(rad(formula), shown, "{formula} in radians");
    }
    for degrees in (0..=360).step_by(7) {
        assert_eq!(sci(&format!("sin({degrees})^2+cos({degrees})^2")), "1", "{degrees}");
        assert_eq!(sci(&format!("sin(-{degrees})+sin({degrees})")), "0", "{degrees}");
    }
    for degrees in (-80..=80).step_by(10) {
        assert_eq!(sci(&format!("asin(sin({degrees}))")), degrees.to_string(), "asin(sin({degrees}))");
        assert_eq!(sci(&format!("atan(tan({degrees}))")), degrees.to_string(), "atan(tan({degrees}))");
    }
}

#[test]
fn what_has_no_answer_says_so() {
    for (formula, shown) in [
        ("1/0", ZERO_DIVIDE),
        ("5/(3-3)", ZERO_DIVIDE),
        ("-1/0", ZERO_DIVIDE),
        ("0^-1", ZERO_DIVIDE),
        ("0/0", INVALID),
        ("sqrt(-4)", INVALID),
        ("ln(0)", INVALID),
        ("ln(-1)", INVALID),
        ("log(0)", INVALID),
        ("(-8)^0.5", INVALID),
        ("(-1)!", INVALID),
        ("2.5!", INVALID),
        ("10^10000", OVERFLOW),
        ("1e9999*100", OVERFLOW),
        ("3300!", OVERFLOW),
        ("5000!", OVERFLOW),
        ("exp(100000)", OVERFLOW),
        ("0.1^-20000", OVERFLOW),
        ("10^-20000", "0"),
    ] {
        assert_eq!(sci(formula), shown, "{formula}");
    }
    assert_eq!(CalcError::DivideByZero.message(), ZERO_DIVIDE);
    assert_eq!(rad("sin(1e30)"), INVALID, "its digits do not say where in the turn it is");
}

// ── The keys ─────────────────────────────────────────────────────────────

#[test]
fn the_standard_view_works_as_a_pocket_calculator() {
    for (keys, shown) in [
        ("", "0"),
        ("=", "0"),
        ("3 =", "3"),
        ("2 + 3 =", "5"),
        ("2 + 3 * 4 =", "20"),
        ("2 * 3 + 4 =", "10"),
        ("10 - 3 - 2 =", "5"),
        ("0.1 + 0.2 =", "0.3"),
        ("1.5 + 2.5 =", "4"),
        (".5 + .5 =", "1"),
        ("1 / 3 * 3 =", "1"),
        ("5 * =", "25"),
        ("2 + 3 = =", "8"),
        ("2 + 3 = = =", "11"),
        ("2 * 3 = = =", "54"),
        ("2 + * 3 =", "6"),
        ("2 + 3 CE 4 =", "6"),
        ("2 + 3 C", "0"),
        ("2 + 3 C 7", "7"),
        ("12 + 5", "5"),
        ("12 +", "12"),
        ("9 rt", "3"),
        ("2 rt", "1.414213562373095"),
        ("5 sq", "25"),
        ("4 1/x", "0.25"),
        ("3 1/x 1/x", "3"),
        ("5 neg", "-5"),
        ("5 neg neg", "5"),
        ("2 + 3 neg =", "-1"),
        ("2 + 3 = neg", "-5"),
        ("50 %", "0.5"),
        ("200 + 10 % =", "220"),
        ("200 - 10 % =", "180"),
        ("200 * 10 % =", "20"),
        ("123 bs", "12"),
        ("5 bs", "0"),
        ("1.5 bs bs", "1"),
        ("2 + 3 = bs", "5"),
        ("0 0 7", "7"),
        ("0 . 5", "0.5"),
        ("1 . . 5", "1.5"),
        ("12345678901234567890", "1234567890123456"),
        ("7 / 0 =", ZERO_DIVIDE),
        ("0 / 0 =", INVALID),
        ("0 1/x", ZERO_DIVIDE),
        ("9 neg rt", INVALID),
        ("7 / 0 = + 3", "3"),
        ("7 / 0 = + =", ZERO_DIVIDE),
        ("7 / 0 = C", "0"),
        ("7 / 0 = CE", "0"),
        ("7 / 0 = 5", "5"),
        ("7 / 0 = 5 + 1 =", "6"),
        ("9999999999999999 * 9999999999999999 =", "9.999999999999998e31"),
        ("3 + 4 = 5 * 2 =", "10"),
        ("4 sq + 3 sq = rt", "5"),
    ] {
        assert_eq!(standard(keys), shown, "{keys}");
    }
    // The line above the number: the operation waiting, then what was
    // worked out.
    let mut calculator = Calculator::new(View::Standard);
    pressing(&mut calculator, "12 +");
    assert_eq!(calculator.expression(), "12 +");
    pressing(&mut calculator, "5 =");
    assert_eq!((calculator.expression().as_str(), calculator.display().as_str()), ("12 + 5 =", "17"));
}

#[test]
fn the_memory_keys_keep_a_number_aside() {
    for (keys, shown) in [
        ("5 MS C MR", "5"),
        ("5 MS 3 M+ MR", "8"),
        ("5 MS 3 M- MR", "2"),
        ("5 M+ M+ MR", "10"),
        ("5 M- MR", "-5"),
        ("5 MS MC 9 MR", "9"),
        ("2 MS 3 * MR =", "6"),
        ("4 MS 5 + MR =", "9"),
        ("5 MS 7", "7"),
        ("2 + 3 = MS C MR * 2 =", "10"),
        ("7 / 0 = MR", ZERO_DIVIDE),
    ] {
        assert_eq!(standard(keys), shown, "{keys}");
    }
    let mut calculator = Calculator::new(View::Standard);
    assert_eq!(calculator.memory, None);
    pressing(&mut calculator, "5 MS C");
    assert_eq!(calculator.memory, Some(Dec::from_int(5)), "C leaves the memory");
    pressing(&mut calculator, "MC");
    assert_eq!(calculator.memory, None);
    // The scientific view stores what its formula comes to.
    let mut calculator = Calculator::new(View::Scientific);
    pressing(&mut calculator, "2 + 3 MS");
    assert_eq!(calculator.memory, Some(Dec::from_int(5)));
    assert_eq!(calculator.expression(), "2+3");
    pressing(&mut calculator, "* MR =");
    assert_eq!(calculator.display(), "17");
    pressing(&mut calculator, "C MR");
    assert_eq!(calculator.display(), "5");
}

#[test]
fn the_scientific_view_takes_a_formula() {
    for (keys, shown) in [
        ("2 + 3 * 4 =", "14"),
        ("( 2 + 3 ) * 4 =", "20"),
        ("( 2 + 3 ) x^y 2 =", "25"),
        ("sin 30 ) =", "0.5"),
        ("sin 30 =", "0.5"),
        ("5 n! =", "120"),
        ("π =", "3.141592653589793"),
        ("2 π =", "6.283185307179586"),
        ("e x^y 2 =", "7.38905609893065"),
        ("ln e ) =", "1"),
        ("log 1000 =", "3"),
        ("|x| neg 5 =", "5"),
        ("rt 9 =", "3"),
        ("4 sq =", "16"),
        ("4 1/x =", "0.25"),
        ("50 % =", "0.5"),
        ("neg 5 + 2 =", "-3"),
        ("2 + 3 = * 2 =", "10"),
        ("2 + 3 = sq =", "25"),
        ("2 + 3 = 7 =", "7"),
        ("7 = Ans + Ans =", "14"),
        ("12 bs =", "1"),
        ("2 + sin bs 3 =", "5"),
        ("2 + 3 CE 4 =", "4"),
        ("1 / 0 =", ZERO_DIVIDE),
        ("2 + =", INVALID),
        ("1 / 0 = 4 =", "4"),
        ("DEG sin π ) =", "0"),
        ("DEG DEG sin 90 =", "1"),
        ("tan 90 =", INVALID),
        ("=", "0"),
    ] {
        assert_eq!(scientific(keys), shown, "{keys}");
    }
    let mut calculator = Calculator::new(View::Scientific);
    pressing(&mut calculator, "2 + 3 * 4");
    assert_eq!((calculator.expression().as_str(), calculator.display().as_str()), ("2+3×4", "0"));
    pressing(&mut calculator, "=");
    assert_eq!((calculator.expression().as_str(), calculator.display().as_str()), ("2+3×4 =", "14"));
    // The other view starts from the number shown.
    calculator.set_view(View::Standard);
    pressing(&mut calculator, "+ 1 =");
    assert_eq!(calculator.display(), "15");
}

#[test]
fn the_last_results_are_kept_and_taken_back() {
    let mut calculator = Calculator::new(View::Standard);
    pressing(&mut calculator, "2 + 3 = 4 * 5 = 9 rt");
    assert_eq!(calculator.history, [("2 + 3".to_string(), "5".to_string()), ("4 × 5".into(), "20".into()), ("√(9)".into(), "3".into())]);
    calculator.recall(1);
    assert_eq!(calculator.display(), "20");
    pressing(&mut calculator, "+ 1 =");
    assert_eq!(calculator.display(), "21");
    calculator.recall(99);
    assert_eq!(calculator.display(), "21", "no such result");
    // An error is no result.
    pressing(&mut calculator, "1 / 0 =");
    assert_eq!(calculator.history.len(), 4);
    pressing(&mut calculator, "C");
    assert_eq!(calculator.history.len(), 4, "C leaves the history");
    for n in 0..30 {
        pressing(&mut calculator, &format!("{n} + 1 ="));
    }
    assert_eq!(calculator.history.len(), HISTORY);
    assert_eq!(calculator.history.last().unwrap(), &("29 + 1".to_string(), "30".to_string()));
    assert_eq!(calculator.history[0].0, "10 + 1", "the oldest go");
    // In a formula a result goes where a number can.
    let mut calculator = Calculator::new(View::Scientific);
    pressing(&mut calculator, "6 * 7 = 1 +");
    calculator.recall(0);
    assert_eq!(calculator.expression(), "1+42");
    pressing(&mut calculator, "=");
    assert_eq!(calculator.display(), "43");
}

#[test]
fn the_display_is_copied_and_a_number_pasted() {
    let mut calculator = Calculator::new(View::Standard);
    pressing(&mut calculator, "1 / 8 =");
    assert_eq!(calculator.copy(), "0.125");
    assert!(calculator.paste(" 12.5\r\n"));
    pressing(&mut calculator, "* 2 =");
    assert_eq!(calculator.display(), "25");
    assert!(!calculator.paste("twelve"));
    assert!(!calculator.paste(""));
    assert_eq!(calculator.display(), "25");
    pressing(&mut calculator, "2 +");
    assert!(calculator.paste("-3"));
    pressing(&mut calculator, "=");
    assert_eq!(calculator.display(), "-1");
    let mut calculator = Calculator::new(View::Scientific);
    assert!(calculator.paste("(1+2)*3"));
    assert_eq!(calculator.expression(), "(1+2)*3");
    pressing(&mut calculator, "=");
    assert_eq!(calculator.display(), "9");
    assert!(!calculator.paste("1+*"));
    pressing(&mut calculator, "2 *");
    assert!(calculator.paste("21"));
    pressing(&mut calculator, "=");
    assert_eq!(calculator.display(), "42");
}

#[test]
fn the_keyboard_types_the_keys() {
    for (character, view, key) in [
        ('7', View::Standard, Some(Key::Digit(7))),
        ('0', View::Scientific, Some(Key::Digit(0))),
        ('.', View::Standard, Some(Key::Point)),
        (',', View::Standard, Some(Key::Point)),
        ('+', View::Standard, Some(Key::Op(Op::Add))),
        ('-', View::Standard, Some(Key::Op(Op::Sub))),
        ('*', View::Scientific, Some(Key::Op(Op::Mul))),
        ('x', View::Standard, Some(Key::Op(Op::Mul))),
        ('x', View::Scientific, None),
        ('/', View::Standard, Some(Key::Op(Op::Div))),
        ('=', View::Standard, Some(Key::Equals)),
        ('\r', View::Scientific, Some(Key::Equals)),
        ('%', View::Standard, Some(Key::Percent)),
        ('\u{8}', View::Standard, Some(Key::Backspace)),
        ('\u{1b}', View::Standard, Some(Key::Clear)),
        ('@', View::Standard, Some(Key::Root)),
        ('r', View::Standard, Some(Key::Reciprocal)),
        ('q', View::Standard, Some(Key::Square)),
        ('(', View::Standard, None),
        ('(', View::Scientific, Some(Key::Insert("("))),
        (')', View::Scientific, Some(Key::Insert(")"))),
        ('^', View::Scientific, Some(Key::Insert("^"))),
        ('!', View::Scientific, Some(Key::Insert("!"))),
        ('s', View::Scientific, Some(Key::Insert("sin("))),
        ('s', View::Standard, None),
        ('C', View::Scientific, Some(Key::Insert("cos("))),
        ('t', View::Scientific, Some(Key::Insert("tan("))),
        ('l', View::Scientific, Some(Key::Insert("ln("))),
        ('g', View::Scientific, Some(Key::Insert("log("))),
        ('p', View::Scientific, Some(Key::Insert("π"))),
        ('e', View::Scientific, Some(Key::Insert("e"))),
        ('a', View::Scientific, Some(Key::Insert("Ans"))),
        ('#', View::Scientific, None),
        (' ', View::Standard, None),
    ] {
        assert_eq!(typed(character, view), key, "{character:?} in {view:?}");
    }
    assert_eq!(pressed(0x2E), Some(Key::ClearEntry), "Delete");
    assert_eq!(pressed(0x78), Some(Key::Negate), "F9");
    assert_eq!(pressed(0x41), None);
    // Every text a key puts into a formula is one the formulas know.
    for button in SCIENTIFIC.iter().flatten() {
        if let Key::Insert(text) = button.key {
            let formula = match text {
                "(" => "(2".to_string(),
                ")" => "(2)".to_string(),
                "^" | "!" => format!("2{text}{}", if text == "^" { "2" } else { "" }),
                name => format!("{name}{}", if name.ends_with('(') { "0.5)" } else { "" }),
            };
            assert!(expr::evaluate(&formula, Angle::Degrees, Dec::ONE).is_ok(), "{formula}");
        }
    }
}

// ── The window ───────────────────────────────────────────────────────────

#[test]
fn the_keys_are_laid_out_in_rows_that_do_not_overlap() {
    let standard = layout(View::Standard, false);
    assert_eq!((standard.width, standard.height), (256, 378));
    assert_eq!(standard.display, (10, 10, 246, 82));
    assert_eq!(standard.keys.len(), 5 + 24);
    assert_eq!(standard.history, None);
    let labelled = |layout: &Layout, label: &str| layout.keys.iter().find(|(_, button)| button.label == label).map(|(rect, _)| *rect).unwrap();
    assert_eq!(labelled(&standard, "MC"), (10, 90, 54, 116));
    assert_eq!(labelled(&standard, "MS"), (202, 90, 246, 116));
    assert_eq!(labelled(&standard, "%"), (10, 120, 66, 158));
    assert_eq!(labelled(&standard, "7"), (10, 204, 66, 242));
    assert_eq!(labelled(&standard, "="), (190, 330, 246, 368));
    let scientific = layout(View::Scientific, false);
    assert_eq!((scientific.width, scientific.height), (436, 378));
    assert_eq!(scientific.keys.len(), 5 + 42);
    assert_eq!(labelled(&scientific, "DEG"), (10, 120, 66, 158));
    assert_eq!(labelled(&scientific, "%"), (190, 120, 246, 158));
    assert_eq!(labelled(&scientific, "="), (370, 330, 426, 368));
    assert_eq!(labelled(&scientific, "MS").2, 426);
    let with_history = layout(View::Scientific, true);
    assert_eq!((with_history.width, with_history.height), (436 + HISTORY_WIDTH + 10, 378));
    assert_eq!(with_history.history, Some((436, 10, 646, 368)));
    assert_eq!(with_history.keys, scientific.keys);
    let rows = history_rows(with_history.history.unwrap());
    assert_eq!(rows.len(), 8);
    assert_eq!((rows[0], rows[7]), ((436, 36, 646, 76), (436, 316, 646, 356)));
    for layout in [&standard, &scientific, &with_history] {
        let mut rects: Vec<Rect> = layout.keys.iter().map(|(rect, _)| *rect).collect();
        rects.push(layout.display);
        rects.extend(layout.history);
        for (index, a) in rects.iter().enumerate() {
            assert!(a.0 >= 10 && a.1 >= 10 && a.2 <= layout.width - 10 && a.3 <= layout.height - 10 && a.0 < a.2 && a.1 < a.3, "{a:?} is inside");
            for b in &rects[index + 1..] {
                assert!(a.2 <= b.0 || b.2 <= a.0 || a.3 <= b.1 || b.3 <= a.1, "{a:?} and {b:?} overlap");
            }
        }
        // Every key's label is its own.
        let mut labels: Vec<&str> = layout.keys.iter().map(|(_, button)| button.label).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), layout.keys.len());
    }
    // The number in the largest of the display's sizes that fits it.
    assert_eq!(DISPLAY_SIZES, [30, 22, 17]);
    for (chars, font) in [(1, 0), (13, 0), (14, 1), (17, 1), (18, 2), (21, 2), (60, 2)] {
        assert_eq!(display_font(chars, 220), font, "{chars} characters");
    }
    assert_eq!(display_font(21, 400), 0);
}

const WM_CLOSE: u32 = 0x0010;
const WM_PAINT: u32 = 0x000F;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_COMMAND: u32 = 0x0111;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_LBUTTONUP: u32 = 0x0202;

fn client(ctx: &ApiContext, frame: u32) -> (i32, i32) {
    ctx.shared.borrow().gui.window(frame).map(user::client_size).unwrap()
}

/// Click the keys labelled so, one after another.
fn clicking(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, labels: &str) {
    for label in labels.split_whitespace() {
        let layout = current_layout(ctx, frame).unwrap();
        let (rect, _) = layout.keys.iter().find(|(_, button)| button.label == label).unwrap_or_else(|| panic!("no key {label}"));
        let at = (((rect.1 + rect.3) / 2) as u32) << 16 | ((rect.0 + rect.2) / 2) as u32;
        user::send(ctx, memory, frame, WM_LBUTTONDOWN, 1, at);
        user::send(ctx, memory, frame, WM_LBUTTONUP, 0, at);
    }
}

fn typing(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u32, text: &str) {
    for character in text.chars() {
        user::send(ctx, memory, frame, WM_CHAR, character as u32, 0);
    }
}

#[test]
fn the_window_is_as_large_as_its_keys_and_the_mouse_and_keyboard_press_them() {
    let (ctx, mut memory, _drive) = context("calc-window");
    let frame = open(&ctx, &mut memory).expect("a window");
    assert!(user::is_window(&ctx, frame) && is_window(&ctx, frame));
    assert_eq!(client(&ctx, frame), (256, 378));
    assert_eq!(shown(&ctx, frame), (String::new(), "0".to_string()));
    clicking(&ctx, &mut memory, frame, "7 + 8 =");
    assert_eq!(shown(&ctx, frame), ("7 + 8 =".to_string(), "15".to_string()));
    // A click between the keys presses nothing.
    user::send(&ctx, &mut memory, frame, WM_LBUTTONDOWN, 1, 119 << 16 | 68);
    assert_eq!(shown(&ctx, frame).1, "15");
    typing(&ctx, &mut memory, frame, "2*3\r");
    assert_eq!(shown(&ctx, frame).1, "6");
    typing(&ctx, &mut memory, frame, "0,5+0.25=");
    assert_eq!(shown(&ctx, frame).1, "0.75");
    user::send(&ctx, &mut memory, frame, WM_KEYDOWN, 0x78, 0);
    assert_eq!(shown(&ctx, frame).1, "-0.75", "F9");
    user::send(&ctx, &mut memory, frame, WM_KEYDOWN, 0x2E, 0);
    assert_eq!(shown(&ctx, frame).1, "0", "Delete");
    typing(&ctx, &mut memory, frame, "9\u{1b}");
    assert_eq!(shown(&ctx, frame).1, "0", "Escape");
    user::send(&ctx, &mut memory, frame, WM_PAINT, 0, 0);

    // The scientific view: wider, the number stays.
    typing(&ctx, &mut memory, frame, "4*5=");
    user::send(&ctx, &mut memory, frame, WM_COMMAND, id::SCIENTIFIC, 0);
    assert_eq!(client(&ctx, frame), (436, 378));
    assert_eq!(shown(&ctx, frame).1, "20");
    typing(&ctx, &mut memory, frame, "(1+2)^2\r");
    assert_eq!(shown(&ctx, frame), ("(1+2)^2 =".to_string(), "9".to_string()));
    clicking(&ctx, &mut memory, frame, "sin 3 0 ) + cos 6 0 =");
    assert_eq!(shown(&ctx, frame).1, "1");
    clicking(&ctx, &mut memory, frame, "DEG sin π =");
    assert_eq!(shown(&ctx, frame).1, "0");
    user::send(&ctx, &mut memory, frame, WM_PAINT, 0, 0);

    // The history beside the keys; a click on a row takes its result.
    user::send(&ctx, &mut memory, frame, WM_COMMAND, id::HISTORY, 0);
    assert_eq!(client(&ctx, frame), (436 + HISTORY_WIDTH + 10, 378));
    user::send(&ctx, &mut memory, frame, WM_PAINT, 0, 0);
    let row = history_rows(current_layout(&ctx, frame).unwrap().history.unwrap())[2];
    user::send(&ctx, &mut memory, frame, WM_LBUTTONDOWN, 1, ((row.1 + 5) as u32) << 16 | (row.0 + 5) as u32);
    assert_eq!(shown(&ctx, frame).1, "9", "the third from the newest");
    user::send(&ctx, &mut memory, frame, WM_COMMAND, id::CLEAR_HISTORY, 0);
    user::send(&ctx, &mut memory, frame, WM_COMMAND, id::HISTORY, 0);
    user::send(&ctx, &mut memory, frame, WM_COMMAND, id::STANDARD, 0);
    assert_eq!(client(&ctx, frame), (256, 378));

    // Closing ends the program.
    user::send(&ctx, &mut memory, frame, WM_CLOSE, 0, 0);
    assert!(!user::is_window(&ctx, frame) && !is_window(&ctx, frame));
}

/// #2287: a digit held while the window was busy is one WM_CHAR with a
/// count, and pressed as often.
#[test]
fn a_digit_with_a_repeat_count_is_pressed_as_often() {
    let (ctx, mut memory, _drive) = context("calc-repeat");
    let frame = open(&ctx, &mut memory).expect("a window");
    user::send(&ctx, &mut memory, frame, WM_CHAR, '7' as u32, 0x0008_0003);
    assert_eq!(shown(&ctx, frame).1, "777");
}

#[test]
fn the_number_goes_to_the_clipboard_and_back() {
    let (ctx, mut memory, _drive) = context("calc-clipboard");
    let frame = open(&ctx, &mut memory).expect("a window");
    typing(&ctx, &mut memory, frame, "1/8=");
    user::send(&ctx, &mut memory, frame, WM_COMMAND, id::COPY, 0);
    assert_eq!(ui::pasted_text(&ctx, &mut memory, frame).as_deref(), Some("0.125"));
    typing(&ctx, &mut memory, frame, "\u{1b}");
    assert_eq!(shown(&ctx, frame).1, "0");
    user::send(&ctx, &mut memory, frame, WM_COMMAND, id::PASTE, 0);
    assert_eq!(shown(&ctx, frame).1, "0.125");
    // Text that is no number changes nothing.
    ui::copy_text(&ctx, &mut memory, frame, "one eighth");
    user::send(&ctx, &mut memory, frame, WM_COMMAND, id::PASTE, 0);
    assert_eq!(shown(&ctx, frame).1, "0.125");
    // Ctrl+V with the keyboard.
    ui::copy_text(&ctx, &mut memory, frame, "42");
    ctx.shared.borrow_mut().gui.keys[0x11] = 0x80;
    user::send(&ctx, &mut memory, frame, WM_KEYDOWN, 0x56, 0);
    typing(&ctx, &mut memory, frame, "7");
    ctx.shared.borrow_mut().gui.keys[0x11] = 0;
    assert_eq!(shown(&ctx, frame).1, "42", "a character typed with Ctrl is no key");
    user::send(&ctx, &mut memory, frame, WM_CLOSE, 0, 0);
}
