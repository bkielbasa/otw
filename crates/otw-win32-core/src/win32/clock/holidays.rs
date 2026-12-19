//! Public holidays, for the clock's calendar: the rules of a few
//! countries (and their regions where the days differ), worked out for
//! any year from [`FIRST_YEAR`] on (or a country's own first year).
//!
//! The rules are OTW's own, written from the countries' public law (each
//! region's list names its source; see docs/holidays.md): no data set is
//! copied. A rule is a fixed date, the nth weekday of a month (and days
//! after it), a day counted from Easter (Western or Orthodox), the last
//! weekday before a date or the first on or after one, an equinox, or a
//! day of one year (the days a place sets each year by decree, such as
//! Spain's communities'); some move off
//! a weekend (the US's Friday or Monday, the UK's substitute day, Japan's
//! substitute holiday) or off a Sunday (Canada Day).
#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::calendar::{Date, SATURDAY, SUNDAY};

/// The first year the rules are written for: none are given before it.
pub const FIRST_YEAR: i64 = 2000;

const SUN: u8 = 0;
const MON: u8 = 1;
const TUE: u8 = 2;
const WED: u8 = 3;
const THU: u8 = 4;
const FRI: u8 = 5;

/// In a rule's `only`: the country's own list (its code alone, "CA"),
/// not its regions'.
const NATIONAL: &str = "";

/// Which day a rule falls on in a year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Day {
    /// Month, day.
    Fixed(i64, i64),
    /// Month, weekday (0 Sunday), the nth of the month (-1: the last).
    Nth(i64, u8, i64),
    /// Days after (Western) Easter Sunday.
    Easter(i64),
    /// Days after Orthodox Easter Sunday (on the Gregorian calendar).
    Orthodox(i64),
    /// The last `weekday` before month, day (Germany's Day of Repentance
    /// and Prayer: the Wednesday before 23 November).
    Before(i64, i64, u8),
    /// That year only: year, month, day.
    Once(i64, i64, i64),
    /// Days after the nth weekday of a month: month, weekday, n, days
    /// (Geneva's Fast: the Thursday after the first Sunday of September).
    NthPlus(i64, u8, i64, i64),
    /// Month, day if it is a Friday, else the first Monday of the month
    /// (Ireland's St Brigid's Day).
    FridayOrFirstMonday(i64, i64),
    /// Month, day, or the Saturday before when it is a Sunday (the
    /// Netherlands' King's Day).
    SaturdayIfSunday(i64, i64),
    /// The March (true) or September equinox's day in Japan (the
    /// formula valid from 1980 to 2099).
    Equinox(bool),
    /// The first `weekday` on or after month, day (the ACT's
    /// Reconciliation Day: the Monday on or after 27 May).
    OnOrAfter(i64, i64, u8),
    /// Month, day, only in a year it falls on `weekday` (Neuchâtel keeps
    /// 2 January and 26 December only on a Monday).
    OnlyOn(i64, i64, u8),
    /// Month, day, unless the day before falls on one of the weekdays
    /// (Appenzell's St Stephen's Day, not kept after a Christmas on a
    /// Monday, or a Friday in Ausserrhoden).
    UnlessAfter(i64, i64, &'static [u8]),
    /// Greece's Labour Day under Law 4468/2017, art. 14: 1 May, moved to
    /// another working day when it falls on a Sunday (the Monday after),
    /// in Holy Week or on Easter Sunday or Monday (the Tuesday after
    /// Easter), as each year's decision has done.
    GreekLabourDay,
    /// Glarus' Näfelser Fahrt: the first Thursday of April, or the
    /// Thursday after Easter when that is Holy Thursday.
    NaefelserFahrt,
}

/// What happens to a holiday on a weekend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moved {
    /// Nothing.
    Stays,
    /// The US's federal rule (5 U.S.C. 6103(b), Executive Order 11582): a
    /// Saturday's is kept on the Friday before, a Sunday's on the Monday.
    Observed,
    /// The UK's: a substitute day on the next weekday that is not already
    /// a holiday (Christmas on a Saturday: Monday 27th, Boxing Day Tuesday
    /// 28th).
    Substitute,
    /// On a Sunday only, also kept the Monday after (Canada Day under the
    /// Holidays Act; Queensland's Anzac Day).
    Sunday,
    /// Japan's substitute holiday (Act on National Holidays, art. 3(2)):
    /// a holiday on a Sunday gives the next day that is not a holiday
    /// (before 2007: the Monday, if it is not one).
    Japan,
}

struct Rule {
    name: &'static str,
    day: Day,
    /// The years it holds (both included).
    from: i64,
    to: i64,
    /// Years it does not fall on its day (a royal jubilee moved the UK's
    /// Spring bank holiday): another rule gives that year's.
    not_in: &'static [i64],
    moved: Moved,
    /// The regions of the country it holds in (empty: all).
    only: &'static [&'static str],
}

const ALWAYS: i64 = i64::MAX;

const fn rule(name: &'static str, day: Day) -> Rule {
    Rule { name, day, from: FIRST_YEAR, to: ALWAYS, not_in: &[], moved: Moved::Stays, only: &[] }
}

impl Rule {
    const fn from(self, year: i64) -> Self {
        Rule { from: year, ..self }
    }

    const fn moved(self, moved: Moved) -> Self {
        Rule { moved, ..self }
    }

    const fn only(self, only: &'static [&'static str]) -> Self {
        Rule { only, ..self }
    }

    const fn not_in(self, not_in: &'static [i64]) -> Self {
        Rule { not_in, ..self }
    }

    const fn to(self, year: i64) -> Self {
        Rule { to: year, ..self }
    }
}

/// A country's rules.
struct Country {
    code: &'static str,
    /// The first year its rules are written for (at least [`FIRST_YEAR`]).
    first: i64,
    rules: &'static [Rule],
}

/// A region holidays can be shown for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    /// ISO 3166 ("PL", "DE-BY", and BS 6879's "GB-EAW" for England and
    /// Wales).
    pub code: &'static str,
    /// "Germany: Bavaria".
    pub name: &'static str,
}

/// Every region, in the order a list shows them.
pub const REGIONS: &[Region] = &[
    Region { code: "AU", name: "Australia (national days)" },
    Region { code: "AU-ACT", name: "Australia: Australian Capital Territory" },
    Region { code: "AU-NSW", name: "Australia: New South Wales" },
    Region { code: "AU-NT", name: "Australia: Northern Territory" },
    Region { code: "AU-QLD", name: "Australia: Queensland" },
    Region { code: "AU-QLD-BNE", name: "Australia: Queensland (Brisbane)" },
    Region { code: "AU-SA", name: "Australia: South Australia" },
    Region { code: "AU-TAS", name: "Australia: Tasmania" },
    Region { code: "AU-VIC", name: "Australia: Victoria" },
    Region { code: "AU-WA", name: "Australia: Western Australia" },
    Region { code: "AT", name: "Austria" },
    Region { code: "CA", name: "Canada (federal)" },
    Region { code: "CA-AB", name: "Canada: Alberta" },
    Region { code: "CA-BC", name: "Canada: British Columbia" },
    Region { code: "CA-MB", name: "Canada: Manitoba" },
    Region { code: "CA-NB", name: "Canada: New Brunswick" },
    Region { code: "CA-NL", name: "Canada: Newfoundland and Labrador" },
    Region { code: "CA-NT", name: "Canada: Northwest Territories" },
    Region { code: "CA-NS", name: "Canada: Nova Scotia" },
    Region { code: "CA-NU", name: "Canada: Nunavut" },
    Region { code: "CA-ON", name: "Canada: Ontario" },
    Region { code: "CA-PE", name: "Canada: Prince Edward Island" },
    Region { code: "CA-QC", name: "Canada: Quebec" },
    Region { code: "CA-SK", name: "Canada: Saskatchewan" },
    Region { code: "CA-YT", name: "Canada: Yukon" },
    Region { code: "FR", name: "France" },
    Region { code: "FR-6AE", name: "France: Alsace" },
    Region { code: "FR-57", name: "France: Moselle" },
    Region { code: "DE", name: "Germany (national days)" },
    Region { code: "DE-BW", name: "Germany: Baden-W\u{fc}rttemberg" },
    Region { code: "DE-BY", name: "Germany: Bavaria" },
    Region { code: "DE-BY-AUG", name: "Germany: Bavaria (Augsburg)" },
    Region { code: "DE-BY-CATH", name: "Germany: Bavaria (Catholic communities)" },
    Region { code: "DE-BE", name: "Germany: Berlin" },
    Region { code: "DE-BB", name: "Germany: Brandenburg" },
    Region { code: "DE-HB", name: "Germany: Bremen" },
    Region { code: "DE-HH", name: "Germany: Hamburg" },
    Region { code: "DE-HE", name: "Germany: Hesse" },
    Region { code: "DE-NI", name: "Germany: Lower Saxony" },
    Region { code: "DE-MV", name: "Germany: Mecklenburg-Vorpommern" },
    Region { code: "DE-NW", name: "Germany: North Rhine-Westphalia" },
    Region { code: "DE-RP", name: "Germany: Rhineland-Palatinate" },
    Region { code: "DE-SL", name: "Germany: Saarland" },
    Region { code: "DE-SN", name: "Germany: Saxony" },
    Region { code: "DE-SN-CC", name: "Germany: Saxony (Corpus Christi communities)" },
    Region { code: "DE-ST", name: "Germany: Saxony-Anhalt" },
    Region { code: "DE-SH", name: "Germany: Schleswig-Holstein" },
    Region { code: "DE-TH", name: "Germany: Thuringia" },
    Region { code: "DE-TH-CC", name: "Germany: Thuringia (Corpus Christi communities)" },
    Region { code: "GR", name: "Greece" },
    Region { code: "IE", name: "Ireland" },
    Region { code: "IT", name: "Italy" },
    Region { code: "JP", name: "Japan" },
    Region { code: "NL", name: "Netherlands" },
    Region { code: "PL", name: "Poland" },
    Region { code: "ES", name: "Spain (national days)" },
    Region { code: "ES-AN", name: "Spain: Andalusia" },
    Region { code: "ES-AR", name: "Spain: Aragon" },
    Region { code: "ES-AS", name: "Spain: Asturias" },
    Region { code: "ES-IB", name: "Spain: Balearic Islands" },
    Region { code: "ES-PV", name: "Spain: Basque Country" },
    Region { code: "ES-CN", name: "Spain: Canary Islands" },
    Region { code: "ES-CB", name: "Spain: Cantabria" },
    Region { code: "ES-CL", name: "Spain: Castile and Le\u{f3}n" },
    Region { code: "ES-CM", name: "Spain: Castilla-La Mancha" },
    Region { code: "ES-CT", name: "Spain: Catalonia" },
    Region { code: "ES-CE", name: "Spain: Ceuta" },
    Region { code: "ES-EX", name: "Spain: Extremadura" },
    Region { code: "ES-GA", name: "Spain: Galicia" },
    Region { code: "ES-RI", name: "Spain: La Rioja" },
    Region { code: "ES-MD", name: "Spain: Madrid" },
    Region { code: "ES-ML", name: "Spain: Melilla" },
    Region { code: "ES-MC", name: "Spain: Murcia" },
    Region { code: "ES-NC", name: "Spain: Navarre" },
    Region { code: "ES-VC", name: "Spain: Valencian Community" },
    Region { code: "CH-AG", name: "Switzerland: Aargau" },
    Region { code: "CH-AR", name: "Switzerland: Appenzell Ausserrhoden" },
    Region { code: "CH-AI", name: "Switzerland: Appenzell Innerrhoden" },
    Region { code: "CH-BL", name: "Switzerland: Basel-Landschaft" },
    Region { code: "CH-BS", name: "Switzerland: Basel-Stadt" },
    Region { code: "CH-BE", name: "Switzerland: Bern" },
    Region { code: "CH-FR", name: "Switzerland: Fribourg" },
    Region { code: "CH-FR-CATH", name: "Switzerland: Fribourg (Catholic communes)" },
    Region { code: "CH-FR-REF", name: "Switzerland: Fribourg (Reformed communes)" },
    Region { code: "CH-GE", name: "Switzerland: Geneva" },
    Region { code: "CH-GL", name: "Switzerland: Glarus" },
    Region { code: "CH-GR", name: "Switzerland: Graub\u{fc}nden" },
    Region { code: "CH-JU", name: "Switzerland: Jura" },
    Region { code: "CH-LU", name: "Switzerland: Lucerne" },
    Region { code: "CH-NE", name: "Switzerland: Neuch\u{e2}tel" },
    Region { code: "CH-NW", name: "Switzerland: Nidwalden" },
    Region { code: "CH-OW", name: "Switzerland: Obwalden" },
    Region { code: "CH-SH", name: "Switzerland: Schaffhausen" },
    Region { code: "CH-SZ", name: "Switzerland: Schwyz" },
    Region { code: "CH-SO", name: "Switzerland: Solothurn" },
    Region { code: "CH-SG", name: "Switzerland: St. Gallen" },
    Region { code: "CH-TG", name: "Switzerland: Thurgau" },
    Region { code: "CH-TI", name: "Switzerland: Ticino" },
    Region { code: "CH-UR", name: "Switzerland: Uri" },
    Region { code: "CH-VS", name: "Switzerland: Valais" },
    Region { code: "CH-VD", name: "Switzerland: Vaud" },
    Region { code: "CH-ZG", name: "Switzerland: Zug" },
    Region { code: "CH-ZH", name: "Switzerland: Zurich" },
    Region { code: "GB-EAW", name: "United Kingdom: England and Wales" },
    Region { code: "GB-NIR", name: "United Kingdom: Northern Ireland" },
    Region { code: "GB-SCT", name: "United Kingdom: Scotland" },
    Region { code: "US", name: "United States (federal)" },
];

const COUNTRIES: &[Country] = &[
    // Code du travail, article L3133-1; in Alsace and Moselle also
    // article L3134-13 (Good Friday, 26 December).
    Country {
        code: "FR",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Good Friday", Day::Easter(-2)).only(&["6AE", "57"]),
            rule("Easter Monday", Day::Easter(1)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Victory in Europe Day", Day::Fixed(5, 8)),
            rule("Ascension Day", Day::Easter(39)),
            rule("Whit Monday", Day::Easter(50)),
            rule("Bastille Day", Day::Fixed(7, 14)),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("All Saints' Day", Day::Fixed(11, 1)),
            rule("Armistice Day", Day::Fixed(11, 11)),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("St Stephen's Day", Day::Fixed(12, 26)).only(&["6AE", "57"]),
        ],
    },
    // The Einigungsvertrag (German Unity Day) and each state's
    // Feiertagsgesetz; days of part of a state: Bavaria's FTG art. 1
    // (Assumption Day in communities with a mostly Catholic population,
    // the Peace Festival in Augsburg), Saxony's SächsSFG § 1 with its
    // ordinance (Corpus Christi in named Sorbian Catholic communities),
    // Thuringia's ThürFtG § 2 (Corpus Christi in mostly Catholic
    // communities).
    Country {
        code: "DE",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Epiphany", Day::Fixed(1, 6)).only(&["BW", "BY", "ST"]),
            rule("International Women's Day", Day::Fixed(3, 8)).only(&["BE"]).from(2019),
            rule("International Women's Day", Day::Fixed(3, 8)).only(&["MV"]).from(2023),
            rule("Good Friday", Day::Easter(-2)),
            rule("Easter Sunday", Day::Easter(0)).only(&["BB"]),
            rule("Easter Monday", Day::Easter(1)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Day of Liberation", Day::Once(2020, 5, 8)).only(&["BE"]),
            rule("Day of Liberation", Day::Once(2025, 5, 8)).only(&["BE"]),
            rule("Ascension Day", Day::Easter(39)),
            rule("Whit Sunday", Day::Easter(49)).only(&["BB"]),
            rule("Whit Monday", Day::Easter(50)),
            rule("Corpus Christi", Day::Easter(60)).only(&["BW", "BY", "HE", "NW", "RP", "SL", "SN-CC", "TH-CC"]),
            rule("Peace Festival", Day::Fixed(8, 8)).only(&["BY-AUG"]),
            rule("Assumption Day", Day::Fixed(8, 15)).only(&["SL", "BY-CATH", "BY-AUG"]),
            rule("World Children's Day", Day::Fixed(9, 20)).only(&["TH"]).from(2019),
            rule("German Unity Day", Day::Fixed(10, 3)),
            rule("Reformation Day", Day::Fixed(10, 31)).only(&["BB", "MV", "SN", "ST", "TH"]),
            rule("Reformation Day", Day::Fixed(10, 31)).only(&["HB", "HH", "NI", "SH"]).from(2018),
            // The 500th anniversary: everywhere, that year.
            rule("Reformation Day", Day::Once(2017, 10, 31)),
            rule("All Saints' Day", Day::Fixed(11, 1)).only(&["BW", "BY", "NW", "RP", "SL"]),
            rule("Day of Repentance and Prayer", Day::Before(11, 23, WED)).only(&["SN"]),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("Second Day of Christmas", Day::Fixed(12, 26)),
        ],
    },
    // Law 1157/1981 and the public sector's list of days off; Labour Day
    // moved out of Easter week by the Minister of Labour's decision
    // (2013: 9280/196, FEK B 774; 2016: 12618/288, FEK B 826), and from
    // 2017 under Law 4468/2017, art. 14 (moved off a Sunday, Holy Week
    // and Easter Sunday and Monday: 2021, 2022, 2024). In 2005 (1 May
    // was Easter Sunday) the state did not move it.
    Country {
        code: "GR",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Epiphany", Day::Fixed(1, 6)),
            rule("Clean Monday", Day::Orthodox(-48)),
            rule("Independence Day", Day::Fixed(3, 25)),
            rule("Good Friday", Day::Orthodox(-2)),
            rule("Easter Sunday", Day::Orthodox(0)),
            rule("Easter Monday", Day::Orthodox(1)),
            rule("Labour Day", Day::Fixed(5, 1)).to(2016).not_in(&[2013, 2016]),
            rule("Labour Day", Day::Once(2013, 5, 7)),
            rule("Labour Day", Day::Once(2016, 5, 3)),
            rule("Labour Day", Day::GreekLabourDay).from(2017),
            rule("Whit Monday", Day::Orthodox(50)),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("Ochi Day", Day::Fixed(10, 28)),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("Synaxis of the Mother of God", Day::Fixed(12, 26)),
        ],
    },
    // Ustawa z dnia 18 stycznia 1951 r. o dniach wolnych od pracy, as
    // amended (Epiphany from 2011, Christmas Eve from 2025), and the act of
    // 2018 for 12 November 2018.
    Country {
        code: "PL",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Epiphany", Day::Fixed(1, 6)).from(2011),
            rule("Easter Sunday", Day::Easter(0)),
            rule("Easter Monday", Day::Easter(1)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Constitution Day", Day::Fixed(5, 3)),
            rule("Whit Sunday", Day::Easter(49)),
            rule("Corpus Christi", Day::Easter(60)),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("All Saints' Day", Day::Fixed(11, 1)),
            rule("Independence Day", Day::Fixed(11, 11)),
            rule("Independence Day centenary", Day::Once(2018, 11, 12)),
            rule("Christmas Eve", Day::Fixed(12, 24)).from(2025),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("Second Day of Christmas", Day::Fixed(12, 26)),
        ],
    },
    // The Banking and Financial Dealings Act 1971, the St Andrew's Day Bank
    // Holiday (Scotland) Act 2007, and the royal proclamations that moved
    // or added days.
    Country {
        code: "GB",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)).moved(Moved::Substitute),
            rule("2 January", Day::Fixed(1, 2)).moved(Moved::Substitute).only(&["SCT"]),
            rule("St Patrick's Day", Day::Fixed(3, 17)).moved(Moved::Substitute).only(&["NIR"]),
            rule("Good Friday", Day::Easter(-2)),
            rule("Easter Monday", Day::Easter(1)).only(&["EAW", "NIR"]),
            rule("Royal wedding", Day::Once(2011, 4, 29)),
            rule("Early May bank holiday", Day::Nth(5, MON, 1)).not_in(&[2020]),
            rule("Early May bank holiday (VE day)", Day::Once(2020, 5, 8)),
            rule("Coronation of King Charles III", Day::Once(2023, 5, 8)),
            rule("Spring bank holiday", Day::Nth(5, MON, -1)).not_in(&[2002, 2012, 2022]),
            rule("Golden Jubilee", Day::Once(2002, 6, 3)),
            rule("Spring bank holiday", Day::Once(2002, 6, 4)),
            rule("Spring bank holiday", Day::Once(2012, 6, 4)),
            rule("Diamond Jubilee", Day::Once(2012, 6, 5)),
            rule("Spring bank holiday", Day::Once(2022, 6, 2)),
            rule("Platinum Jubilee", Day::Once(2022, 6, 3)),
            rule("Battle of the Boyne", Day::Fixed(7, 12)).moved(Moved::Substitute).only(&["NIR"]),
            rule("Summer bank holiday", Day::Nth(8, MON, 1)).only(&["SCT"]),
            rule("Summer bank holiday", Day::Nth(8, MON, -1)).only(&["EAW", "NIR"]),
            rule("State funeral of Queen Elizabeth II", Day::Once(2022, 9, 19)),
            rule("St Andrew's Day", Day::Fixed(11, 30)).moved(Moved::Substitute).only(&["SCT"]).from(2007),
            rule("Christmas Day", Day::Fixed(12, 25)).moved(Moved::Substitute),
            rule("Boxing Day", Day::Fixed(12, 26)).moved(Moved::Substitute),
        ],
    },
    // 5 U.S.C. 6103 (Juneteenth from 2021).
    Country {
        code: "US",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)).moved(Moved::Observed),
            rule("Birthday of Martin Luther King, Jr.", Day::Nth(1, MON, 3)),
            rule("Washington's Birthday", Day::Nth(2, MON, 3)),
            rule("Memorial Day", Day::Nth(5, MON, -1)),
            rule("Juneteenth National Independence Day", Day::Fixed(6, 19)).moved(Moved::Observed).from(2021),
            rule("Independence Day", Day::Fixed(7, 4)).moved(Moved::Observed),
            rule("Labor Day", Day::Nth(9, MON, 1)),
            rule("Columbus Day", Day::Nth(10, MON, 2)),
            rule("Veterans Day", Day::Fixed(11, 11)).moved(Moved::Observed),
            rule("Thanksgiving Day", Day::Nth(11, THU, 4)),
            rule("Christmas Day", Day::Fixed(12, 25)).moved(Moved::Observed),
        ],
    },
    // Australia: the days every state and territory keeps, and each
    // one's law: New South Wales' Public Holidays Act 2010 (Easter Sunday
    // from 2011; the 2026 and 2027 orders for the Monday after Anzac
    // Day), Victoria's Public Holidays Act 1993 (Easter Sunday from 2016,
    // the Friday before the AFL Grand Final from 2015, set each year),
    // Queensland's Holidays Act 1983 (Labour Day in October from 2013 to
    // 2015, the Queen's Birthday in October in 2012 and from 2016, Easter
    // Sunday from 2017; Brisbane's Royal Queensland Show day, appointed
    // each year), South Australia's Holidays Act 1910 (the Adelaide Cup
    // moved to March by proclamation from 2006) and Public Holidays Act
    // 2023 (from 2024), Western Australia's Public and Bank Holidays Act
    // 1972 (Easter Sunday from 2022; the Sovereign's Birthday appointed
    // each year by proclamation; the Amendment Act 2026's days from 2028),
    // Tasmania's Statutory Holidays Act 2000 (Easter Tuesday until 2010,
    // Easter Sunday from 2027), the ACT's Holidays Act 1958 (Canberra Day
    // on the second Monday of March from 2008, Easter Sunday from 2016,
    // Reconciliation Day from 2018; the Mondays after Anzac Day declared
    // for 2020 and 2026), the Northern Territory's Public Holidays Act
    // 1981 (Easter Sunday from 2024).
    Country {
        code: "AU",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)).moved(Moved::Substitute),
            rule("Australia Day", Day::Fixed(1, 26)).moved(Moved::Substitute),
            rule("Labour Day", Day::Nth(3, MON, 1)).only(&["WA"]).to(2027),
            // From 2028 the second Monday, the third in a state election
            // year (2029, 2033, 2037).
            rule("Labour Day", Day::Nth(3, MON, 2)).only(&["WA"]).from(2028).not_in(&[2029, 2033, 2037]),
            rule("Labour Day", Day::Once(2029, 3, 19)).only(&["WA"]),
            rule("Labour Day", Day::Once(2033, 3, 21)).only(&["WA"]),
            rule("Labour Day", Day::Once(2037, 3, 16)).only(&["WA"]),
            rule("Labour Day", Day::Nth(3, MON, 2)).only(&["VIC"]),
            rule("Eight Hours Day", Day::Nth(3, MON, 2)).only(&["TAS"]),
            rule("Canberra Day", Day::Nth(3, MON, 3)).only(&["ACT"]).to(2007),
            rule("Canberra Day", Day::Nth(3, MON, 2)).only(&["ACT"]).from(2008),
            rule("Adelaide Cup Day", Day::Nth(5, MON, 3)).only(&["SA"]).to(2005),
            rule("Adelaide Cup Day", Day::Nth(3, MON, 2)).only(&["SA"]).from(2006),
            rule("Good Friday", Day::Easter(-2)),
            rule("Easter Saturday", Day::Easter(-1)).only(&["ACT", "NSW", "NT", "QLD", "SA", "VIC"]),
            rule("Easter Saturday", Day::Easter(-1)).only(&["WA"]).from(2028),
            rule("Easter Sunday", Day::Easter(0)).only(&["NSW"]).from(2011),
            rule("Easter Sunday", Day::Easter(0)).only(&["ACT", "VIC"]).from(2016),
            rule("Easter Sunday", Day::Easter(0)).only(&["QLD"]).from(2017),
            rule("Easter Sunday", Day::Easter(0)).only(&["WA"]).from(2022),
            rule("Easter Sunday", Day::Easter(0)).only(&["NT", "SA"]).from(2024),
            rule("Easter Sunday", Day::Easter(0)).only(&["TAS"]).from(2027),
            rule("Easter Monday", Day::Easter(1)),
            rule("Easter Tuesday", Day::Easter(2)).only(&["TAS"]).to(2010),
            rule("Anzac Day", Day::Fixed(4, 25)).only(&[NATIONAL, "NSW", "TAS", "VIC"]),
            rule("Anzac Day", Day::Fixed(4, 25)).moved(Moved::Sunday).only(&["ACT", "NT", "QLD"]),
            rule("Anzac Day", Day::Fixed(4, 25)).moved(Moved::Sunday).only(&["SA"]).to(2023),
            rule("Anzac Day", Day::Fixed(4, 25)).only(&["SA"]).from(2024),
            rule("Anzac Day", Day::Fixed(4, 25)).moved(Moved::Substitute).only(&["WA"]),
            rule("Anzac Day (additional day)", Day::Once(2020, 4, 27)).only(&["ACT"]),
            rule("Anzac Day (additional day)", Day::Once(2026, 4, 27)).only(&["ACT", "NSW"]),
            rule("Anzac Day (additional day)", Day::Once(2027, 4, 26)).only(&["NSW"]),
            rule("Labour Day", Day::Nth(5, MON, 1)).only(&["QLD"]).to(2012),
            rule("Labour Day", Day::Nth(5, MON, 1)).only(&["QLD"]).from(2016),
            rule("May Day", Day::Nth(5, MON, 1)).only(&["NT"]),
            rule("Reconciliation Day", Day::OnOrAfter(5, 27, MON)).only(&["ACT"]).from(2018),
            rule("Foundation Day", Day::Nth(6, MON, 1)).only(&["WA"]).to(2011),
            rule("Western Australia Day", Day::Nth(6, MON, 1)).only(&["WA"]).from(2012).to(2027),
            rule("Queen's Birthday", Day::Nth(6, MON, 2)).only(&["ACT", "NSW", "NT", "SA", "TAS", "VIC"]).to(2022),
            rule("King's Birthday", Day::Nth(6, MON, 2)).only(&["ACT", "NSW", "NT", "SA", "TAS", "VIC"]).from(2023),
            rule("Queen's Birthday", Day::Nth(6, MON, 2)).only(&["QLD"]).to(2011),
            rule("Queen's Diamond Jubilee", Day::Once(2012, 6, 11)).only(&["QLD"]),
            rule("Queen's Birthday", Day::Once(2012, 10, 1)).only(&["QLD"]),
            rule("Queen's Birthday", Day::Nth(6, MON, 2)).only(&["QLD"]).from(2013).to(2015),
            rule("King's Birthday", Day::Nth(6, MON, 2)).only(&["WA"]).from(2028),
            rule("Royal Queensland Show", Day::Once(2023, 8, 16)).only(&["QLD-BNE"]),
            rule("Royal Queensland Show", Day::Once(2024, 8, 14)).only(&["QLD-BNE"]),
            rule("Royal Queensland Show", Day::Once(2025, 8, 13)).only(&["QLD-BNE"]),
            rule("Royal Queensland Show", Day::Once(2026, 8, 12)).only(&["QLD-BNE"]),
            rule("Royal Queensland Show", Day::Once(2027, 8, 11)).only(&["QLD-BNE"]),
            rule("Picnic Day", Day::Nth(8, MON, 1)).only(&["NT"]),
            rule("National Day of Mourning", Day::Once(2022, 9, 22)),
            // Western Australia's Sovereign's Birthday, appointed each
            // year by proclamation (the years published here).
            rule("Queen's Birthday", Day::Once(2011, 10, 28)).only(&["WA"]),
            rule("Queen's Birthday", Day::Once(2021, 9, 27)).only(&["WA"]),
            rule("King's Birthday", Day::Once(2022, 9, 26)).only(&["WA"]),
            rule("King's Birthday", Day::Once(2023, 9, 25)).only(&["WA"]),
            rule("King's Birthday", Day::Once(2024, 9, 23)).only(&["WA"]),
            rule("King's Birthday", Day::Once(2025, 9, 29)).only(&["WA"]),
            rule("King's Birthday", Day::Once(2026, 9, 28)).only(&["WA"]),
            rule("King's Birthday", Day::Once(2027, 9, 27)).only(&["WA"]),
            // Victoria's Friday before the AFL Grand Final, set each year.
            rule("Friday before the AFL Grand Final", Day::Once(2015, 10, 2)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2016, 9, 30)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2017, 9, 29)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2018, 9, 28)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2019, 9, 27)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2020, 10, 23)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2021, 9, 24)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2022, 9, 23)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2023, 9, 29)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2024, 9, 27)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2025, 9, 26)).only(&["VIC"]),
            rule("Friday before the AFL Grand Final", Day::Once(2026, 9, 25)).only(&["VIC"]),
            rule("Labour Day", Day::Nth(10, MON, 1)).only(&["ACT", "NSW", "SA"]),
            rule("Labour Day", Day::Nth(10, MON, 1)).only(&["QLD"]).from(2013).to(2015),
            rule("Queen's Birthday", Day::Nth(10, MON, 1)).only(&["QLD"]).from(2016).to(2022),
            rule("King's Birthday", Day::Nth(10, MON, 1)).only(&["QLD"]).from(2023),
            rule("Melbourne Cup", Day::Nth(11, TUE, 1)).only(&["VIC"]),
            rule("Western Australia Day", Day::Nth(11, MON, 2)).only(&["WA"]).from(2028),
            rule("Christmas Day", Day::Fixed(12, 25)).moved(Moved::Substitute),
            rule("Boxing Day", Day::Fixed(12, 26)).moved(Moved::Substitute).only(&[NATIONAL, "ACT", "NSW", "NT", "QLD", "TAS", "VIC", "WA"]),
            rule("Proclamation Day", Day::Fixed(12, 26)).moved(Moved::Substitute).only(&["SA"]),
        ],
    },
    // Feiertagsruhegesetz 1957, § 1.
    Country {
        code: "AT",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Epiphany", Day::Fixed(1, 6)),
            rule("Easter Monday", Day::Easter(1)),
            rule("National Holiday", Day::Fixed(5, 1)),
            rule("Ascension Day", Day::Easter(39)),
            rule("Whit Monday", Day::Easter(50)),
            rule("Corpus Christi", Day::Easter(60)),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("National Day", Day::Fixed(10, 26)),
            rule("All Saints' Day", Day::Fixed(11, 1)),
            rule("Immaculate Conception", Day::Fixed(12, 8)),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("St Stephen's Day", Day::Fixed(12, 26)),
        ],
    },
    // Canada: the Canada Labour Code's general holidays (s. 166) for
    // "CA", each province's employment standards law for its own
    // (Alberta's Employment Standards Code, British Columbia's Employment
    // Standards Act, Manitoba's Employment Standards Code, New Brunswick's
    // Employment Standards Act, Newfoundland and Labrador's Labour
    // Standards Act, Nova Scotia's Labour Standards Code, Ontario's
    // Employment Standards Act 2000, Prince Edward Island's Employment
    // Standards Act, Quebec's Act respecting labour standards and National
    // Holiday Act, The Saskatchewan Employment Act), each territory's
    // (Yukon's Employment Standards Act: National Indigenous Peoples Day
    // from 2017, 30 September from 2023; the Northwest Territories'
    // Employment Standards Act: 21 June from 2001, 30 September from
    // 2022; Nunavut's Labour Standards Act: Nunavut Day from 2020, 30
    // September from 2022), and the Holidays Act for Canada Day on a
    // Sunday (the 2nd of July).
    Country {
        code: "CA",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Family Day", Day::Nth(2, MON, 3)).only(&["AB"]),
            rule("Family Day", Day::Nth(2, MON, 3)).only(&["SK"]).from(2007),
            rule("Family Day", Day::Nth(2, MON, 3)).only(&["ON"]).from(2008),
            rule("Family Day", Day::Nth(2, MON, 3)).only(&["NB"]).from(2018),
            rule("Family Day", Day::Nth(2, MON, 2)).only(&["BC"]).from(2013).to(2018),
            rule("Family Day", Day::Nth(2, MON, 3)).only(&["BC"]).from(2019),
            rule("Louis Riel Day", Day::Nth(2, MON, 3)).only(&["MB"]).from(2008),
            rule("Islander Day", Day::Nth(2, MON, 3)).only(&["PE"]).from(2009),
            rule("Heritage Day", Day::Nth(2, MON, 3)).only(&["NS"]).from(2015),
            rule("Good Friday", Day::Easter(-2)),
            // The Monday before 25 May.
            rule("Victoria Day", Day::Before(5, 25, MON)).only(&[NATIONAL, "AB", "BC", "MB", "NT", "NU", "ON", "SK", "YT"]),
            rule("National Patriotes' Day", Day::Before(5, 25, MON)).only(&["QC"]).from(2003),
            rule("National Holiday", Day::Fixed(6, 24)).moved(Moved::Sunday).only(&["QC"]),
            rule("National Indigenous Peoples Day", Day::Fixed(6, 21)).only(&["NT"]).from(2001),
            rule("National Indigenous Peoples Day", Day::Fixed(6, 21)).only(&["YT"]).from(2017),
            rule("Canada Day", Day::Fixed(7, 1)).moved(Moved::Sunday),
            rule("Nunavut Day", Day::Fixed(7, 9)).only(&["NU"]).from(2020),
            rule("British Columbia Day", Day::Nth(8, MON, 1)).only(&["BC"]),
            rule("New Brunswick Day", Day::Nth(8, MON, 1)).only(&["NB"]),
            rule("Saskatchewan Day", Day::Nth(8, MON, 1)).only(&["SK"]),
            rule("Civic Holiday", Day::Nth(8, MON, 1)).only(&["NT", "NU"]),
            rule("Discovery Day", Day::Nth(8, MON, 3)).only(&["YT"]),
            rule("Labour Day", Day::Nth(9, MON, 1)),
            rule("National Day for Truth and Reconciliation", Day::Fixed(9, 30)).only(&[NATIONAL]).from(2021),
            rule("National Day for Truth and Reconciliation", Day::Fixed(9, 30)).only(&["NT", "NU", "PE"]).from(2022),
            rule("National Day for Truth and Reconciliation", Day::Fixed(9, 30)).only(&["BC", "YT"]).from(2023),
            rule("National Day for Truth and Reconciliation", Day::Fixed(9, 30)).only(&["MB"]).from(2024),
            rule("Thanksgiving", Day::Nth(10, MON, 2)).only(&[NATIONAL, "AB", "BC", "MB", "NT", "NU", "ON", "QC", "SK", "YT"]),
            rule("Remembrance Day", Day::Fixed(11, 11)).only(&[NATIONAL, "AB", "BC", "NB", "NL", "NT", "NU", "PE", "SK", "YT"]),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("Boxing Day", Day::Fixed(12, 26)).only(&[NATIONAL, "ON"]),
        ],
    },
    // Each canton's law on public holidays (Zurich's Ruhetags- und
    // Ladenöffnungsgesetz, Bern's Gesetz über die Ruhetage, Basel-Stadt's
    // Ruhetagsgesetz, Geneva's Loi sur les jours fériés, Vaud's and
    // Ticino's lists of official holidays); for the other twenty the days
    // each canton's law makes equal to a Sunday (Arbeitsgesetz, art. 20a),
    // as SECO's directory of the cantons' days (as of 12 December 2024)
    // gives them, with its parts: Fribourg's Catholic and Reformed
    // communes, Solothurn outside the Bucheggberg district, Aargau's days
    // kept in every district; and the Federal Constitution, art. 110
    // (1 August).
    Country {
        code: "CH",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Berchtold's Day", Day::Fixed(1, 2)).only(&["BE", "FR-REF", "TG", "VD"]),
            rule("Berchtold's Day", Day::OnlyOn(1, 2, MON)).only(&["NE"]),
            rule("Epiphany", Day::Fixed(1, 6)).only(&["TI"]),
            rule("Republic Day", Day::Fixed(3, 1)).only(&["NE"]),
            rule("St Joseph's Day", Day::Fixed(3, 19)).only(&["SZ", "TI", "VS"]),
            rule("N\u{e4}felser Fahrt", Day::NaefelserFahrt).only(&["GL"]),
            rule("Good Friday", Day::Easter(-2)).only(&[
                "AG", "AI", "AR", "BE", "BL", "BS", "FR", "GE", "GL", "GR", "JU", "LU", "NE", "NW", "OW", "SG", "SH", "SO", "SZ", "TG", "UR", "VD", "ZG", "ZH",
            ]),
            rule("Easter Monday", Day::Easter(1))
                .only(&["AI", "AR", "BE", "BL", "BS", "FR-REF", "GE", "GL", "GR", "JU", "SG", "SH", "TG", "TI", "VD", "ZH"]),
            rule("Labour Day", Day::Fixed(5, 1)).only(&["BL", "BS", "JU", "NE", "SH", "TI", "ZH"]),
            rule("Ascension Day", Day::Easter(39)),
            rule("Whit Monday", Day::Easter(50))
                .only(&["AI", "AR", "BE", "BL", "BS", "FR-REF", "GE", "GR", "JU", "SG", "SH", "TG", "TI", "VD", "ZH"]),
            rule("Corpus Christi", Day::Easter(60)).only(&["AI", "FR-CATH", "JU", "LU", "NW", "OW", "SO", "SZ", "TI", "UR", "VS", "ZG"]),
            rule("St Peter and St Paul", Day::Fixed(6, 29)).only(&["TI"]),
            rule("Swiss National Day", Day::Fixed(8, 1)),
            rule("Assumption Day", Day::Fixed(8, 15)).only(&["FR-CATH", "LU", "NW", "OW", "SO", "SZ", "TI", "UR", "VS", "ZG"]),
            // The Thursday after the first Sunday of September.
            rule("Geneva Fast", Day::NthPlus(9, SUN, 1, 4)).only(&["GE"]),
            // The Monday after the third Sunday of September.
            rule("Federal Fast Monday", Day::NthPlus(9, SUN, 3, 1)).only(&["VD"]),
            rule("All Saints' Day", Day::Fixed(11, 1)).only(&["FR-CATH", "GL", "LU", "NW", "OW", "SG", "SO", "SZ", "TI", "UR", "VS", "ZG"]),
            rule("Immaculate Conception", Day::Fixed(12, 8)).only(&["FR-CATH", "NW", "OW", "TI", "UR", "VS", "ZG"]),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("St Stephen's Day", Day::Fixed(12, 26))
                .only(&["BE", "BL", "BS", "FR-REF", "GL", "GR", "LU", "SG", "SH", "TG", "TI", "ZH"]),
            // Not when it would make three days of rest in a row (after a
            // Christmas on a Monday); in Ausserrhoden not after a Christmas
            // on a Monday or a Friday; in Neuchâtel only on a Monday.
            rule("St Stephen's Day", Day::UnlessAfter(12, 26, &[MON])).only(&["AI"]),
            rule("St Stephen's Day", Day::UnlessAfter(12, 26, &[MON, FRI])).only(&["AR"]),
            rule("St Stephen's Day", Day::OnlyOn(12, 26, MON)).only(&["NE"]),
            rule("Restoration of the Republic", Day::Fixed(12, 31)).only(&["GE"]),
        ],
    },
    // Real Decreto 2001/1983, art. 45, and the Estatuto de los
    // Trabajadores, art. 37.2: the days no community may replace; and
    // each community's days, which it sets by decree every year: the
    // national days it keeps (Epiphany, Holy Thursday, St Joseph's or St
    // James' Day, the Monday after a national day on a Sunday) and its
    // own, as the Dirección General de Trabajo's yearly resolution in the
    // BOE lists them (named by its reference), for 2019 to 2027.
    Country {
        code: "ES",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Good Friday", Day::Easter(-2)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("National Day of Spain", Day::Fixed(10, 12)),
            rule("All Saints' Day", Day::Fixed(11, 1)),
            rule("Constitution Day", Day::Fixed(12, 6)),
            rule("Immaculate Conception", Day::Fixed(12, 8)),
            rule("Christmas Day", Day::Fixed(12, 25)),
            // 2019: BOE-A-2018-14369.
            rule("Epiphany (substitute day)", Day::Once(2019, 1, 7)).only(&["AN", "AR", "AS", "CN", "CL", "CE", "EX", "MD", "MC", "ML", "NC"]),
            rule("Andalusia Day", Day::Once(2019, 2, 28)).only(&["AN"]),
            rule("Balearic Islands Day", Day::Once(2019, 3, 1)).only(&["IB"]),
            rule("St Joseph's Day", Day::Once(2019, 3, 19)).only(&["GA", "MC", "NC", "PV", "VC"]),
            rule("Holy Thursday", Day::Once(2019, 4, 18)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI"]),
            rule("Easter Monday", Day::Once(2019, 4, 22)).only(&["IB", "CB", "CM", "CT", "NC", "PV", "RI", "VC"]),
            rule("St George's Day (Aragon Day)", Day::Once(2019, 4, 23)).only(&["AR"]),
            rule("Castile and Leon Day", Day::Once(2019, 4, 23)).only(&["CL"]),
            rule("Community of Madrid Day", Day::Once(2019, 5, 2)).only(&["MD"]),
            rule("Galician Literature Day", Day::Once(2019, 5, 17)).only(&["GA"]),
            rule("Canary Islands Day", Day::Once(2019, 5, 30)).only(&["CN"]),
            rule("Castilla-La Mancha Day", Day::Once(2019, 5, 31)).only(&["CM"]),
            rule("Region of Murcia Day", Day::Once(2019, 6, 10)).only(&["MC"]),
            rule("La Rioja Day", Day::Once(2019, 6, 10)).only(&["RI"]),
            rule("Corpus Christi", Day::Once(2019, 6, 20)).only(&["CM"]),
            rule("St John's Day", Day::Once(2019, 6, 24)).only(&["CT", "VC"]),
            rule("St James' Day", Day::Once(2019, 7, 25)).only(&["CB", "GA", "PV"]),
            rule("Eid al-Adha", Day::Once(2019, 8, 12)).only(&["CE", "ML"]),
            rule("Ceuta Day", Day::Once(2019, 9, 2)).only(&["CE"]),
            rule("Asturias Day (substitute day)", Day::Once(2019, 9, 9)).only(&["AS"]),
            rule("Extremadura Day (substitute day)", Day::Once(2019, 9, 9)).only(&["EX"]),
            rule("National Day of Catalonia", Day::Once(2019, 9, 11)).only(&["CT"]),
            rule("Valencian Community Day", Day::Once(2019, 10, 9)).only(&["VC"]),
            rule("Immaculate Conception (substitute day)", Day::Once(2019, 12, 9)).only(&["AN", "AR", "AS", "CB", "CL", "EX", "MD", "ML", "RI"]),
            rule("St Stephen's Day", Day::Once(2019, 12, 26)).only(&["IB", "CT"]),
            // 2020: BOE-A-2019-14552.
            rule("Epiphany", Day::Once(2020, 1, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CT", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Andalusia Day", Day::Once(2020, 2, 28)).only(&["AN"]),
            rule("St Joseph's Day", Day::Once(2020, 3, 19)).only(&["CM", "GA", "MC", "NC", "PV", "VC"]),
            rule("Melilla Statute of Autonomy Day", Day::Once(2020, 3, 13)).only(&["ML"]),
            rule("Holy Thursday", Day::Once(2020, 4, 9)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI"]),
            rule("Easter Monday", Day::Once(2020, 4, 13)).only(&["IB", "CB", "CM", "CT", "NC", "PV", "RI", "VC"]),
            rule("St George's Day (Aragon Day)", Day::Once(2020, 4, 23)).only(&["AR"]),
            rule("Castile and Leon Day", Day::Once(2020, 4, 23)).only(&["CL"]),
            rule("Community of Madrid Day", Day::Once(2020, 5, 2)).only(&["MD"]),
            rule("Canary Islands Day", Day::Once(2020, 5, 30)).only(&["CN"]),
            rule("Region of Murcia Day", Day::Once(2020, 6, 9)).only(&["MC"]),
            rule("La Rioja Day", Day::Once(2020, 6, 9)).only(&["RI"]),
            rule("Corpus Christi", Day::Once(2020, 6, 11)).only(&["CM"]),
            rule("St John's Day", Day::Once(2020, 6, 24)).only(&["CT", "GA", "VC"]),
            rule("St James' Day", Day::Once(2020, 7, 25)).only(&["GA", "PV"]),
            rule("Day of the Institutions of Cantabria", Day::Once(2020, 7, 28)).only(&["CB"]),
            rule("Eid al-Adha", Day::Once(2020, 7, 31)).only(&["CE", "ML"]),
            rule("Ceuta Day", Day::Once(2020, 9, 2)).only(&["CE"]),
            rule("Asturias Day", Day::Once(2020, 9, 8)).only(&["AS"]),
            rule("Extremadura Day", Day::Once(2020, 9, 8)).only(&["EX"]),
            rule("National Day of Catalonia", Day::Once(2020, 9, 11)).only(&["CT"]),
            rule("La Bien Aparecida", Day::Once(2020, 9, 15)).only(&["CB"]),
            rule("Valencian Community Day", Day::Once(2020, 10, 9)).only(&["VC"]),
            rule("All Saints' Day (substitute day)", Day::Once(2020, 11, 2)).only(&["AN", "AR", "AS", "CL", "EX", "MD"]),
            rule("Constitution Day (substitute day)", Day::Once(2020, 12, 7)).only(&["AN", "AR", "AS", "IB", "CN", "CL", "CE", "EX", "MD", "MC", "ML", "NC", "RI"]),
            rule("St Stephen's Day", Day::Once(2020, 12, 26)).only(&["IB", "CT"]),
            // 2021: BOE-A-2020-13343.
            rule("Epiphany", Day::Once(2021, 1, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CT", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Andalusia Day", Day::Once(2021, 3, 1)).only(&["AN"]),
            rule("Balearic Islands Day", Day::Once(2021, 3, 1)).only(&["IB"]),
            rule("Melilla Statute of Autonomy Day", Day::Once(2021, 3, 13)).only(&["ML"]),
            rule("St Joseph's Day", Day::Once(2021, 3, 19)).only(&["EX", "GA", "MD", "MC", "NC", "PV", "VC"]),
            rule("Holy Thursday", Day::Once(2021, 4, 1)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI"]),
            rule("Easter Monday", Day::Once(2021, 4, 5)).only(&["IB", "CT", "NC", "PV", "RI", "VC"]),
            rule("St George's Day (Aragon Day)", Day::Once(2021, 4, 23)).only(&["AR"]),
            rule("Castile and Leon Day", Day::Once(2021, 4, 23)).only(&["CL"]),
            rule("Community of Madrid Day (substitute day)", Day::Once(2021, 5, 3)).only(&["MD"]),
            rule("Galician Literature Day", Day::Once(2021, 5, 17)).only(&["GA"]),
            rule("Castilla-La Mancha Day", Day::Once(2021, 5, 31)).only(&["CM"]),
            rule("Corpus Christi", Day::Once(2021, 6, 3)).only(&["CM"]),
            rule("Region of Murcia Day", Day::Once(2021, 6, 9)).only(&["MC"]),
            rule("La Rioja Day", Day::Once(2021, 6, 9)).only(&["RI"]),
            rule("St John's Day", Day::Once(2021, 6, 24)).only(&["CT", "VC"]),
            rule("Eid al-Adha", Day::Once(2021, 7, 20)).only(&["CE"]),
            rule("Eid al-Adha", Day::Once(2021, 7, 21)).only(&["ML"]),
            rule("Day of the Institutions of Cantabria", Day::Once(2021, 7, 28)).only(&["CB"]),
            rule("Assumption Day (substitute day)", Day::Once(2021, 8, 16)).only(&["AN", "AR", "AS", "CN", "CL"]),
            rule("Ceuta Day", Day::Once(2021, 9, 2)).only(&["CE"]),
            rule("Asturias Day", Day::Once(2021, 9, 8)).only(&["AS"]),
            rule("Extremadura Day", Day::Once(2021, 9, 8)).only(&["EX"]),
            rule("National Day of Catalonia", Day::Once(2021, 9, 11)).only(&["CT"]),
            rule("La Bien Aparecida", Day::Once(2021, 9, 15)).only(&["CB"]),
            rule("Valencian Community Day", Day::Once(2021, 10, 9)).only(&["VC"]),
            // 2022: BOE-A-2021-17113.
            rule("Epiphany", Day::Once(2022, 1, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CT", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Andalusia Day", Day::Once(2022, 2, 28)).only(&["AN"]),
            rule("Balearic Islands Day", Day::Once(2022, 3, 1)).only(&["IB"]),
            rule("St Joseph's Day", Day::Once(2022, 3, 19)).only(&["VC"]),
            rule("Holy Thursday", Day::Once(2022, 4, 14)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Easter Monday", Day::Once(2022, 4, 18)).only(&["IB", "CT", "NC", "PV", "RI", "VC"]),
            rule("St George's Day (Aragon Day)", Day::Once(2022, 4, 23)).only(&["AR"]),
            rule("Castile and Leon Day", Day::Once(2022, 4, 23)).only(&["CL"]),
            rule("Labour Day (substitute day)", Day::Once(2022, 5, 2)).only(&["AN", "AR", "AS", "CL", "EX", "MC"]),
            rule("Community of Madrid Day", Day::Once(2022, 5, 2)).only(&["MD"]),
            rule("Eid al-Fitr", Day::Once(2022, 5, 3)).only(&["ML"]),
            rule("Galician Literature Day", Day::Once(2022, 5, 17)).only(&["GA"]),
            rule("Canary Islands Day", Day::Once(2022, 5, 30)).only(&["CN"]),
            rule("Castilla-La Mancha Day", Day::Once(2022, 5, 31)).only(&["CM"]),
            rule("Whit Monday", Day::Once(2022, 6, 6)).only(&["CT"]),
            rule("Region of Murcia Day", Day::Once(2022, 6, 9)).only(&["MC"]),
            rule("La Rioja Day", Day::Once(2022, 6, 9)).only(&["RI"]),
            rule("Corpus Christi", Day::Once(2022, 6, 16)).only(&["CM"]),
            rule("St John's Day", Day::Once(2022, 6, 24)).only(&["CT", "GA", "VC"]),
            rule("Eid al-Adha", Day::Once(2022, 7, 9)).only(&["CE"]),
            rule("Eid al-Adha", Day::Once(2022, 7, 11)).only(&["ML"]),
            rule("St James' Day", Day::Once(2022, 7, 25)).only(&["GA", "MD", "NC", "PV"]),
            rule("Day of the Institutions of Cantabria", Day::Once(2022, 7, 28)).only(&["CB"]),
            rule("Our Lady of Africa", Day::Once(2022, 8, 5)).only(&["CE"]),
            rule("Ceuta Day", Day::Once(2022, 9, 2)).only(&["CE"]),
            rule("Fifth Centenary of the First Circumnavigation", Day::Once(2022, 9, 6)).only(&["PV"]),
            rule("Asturias Day", Day::Once(2022, 9, 8)).only(&["AS"]),
            rule("Extremadura Day", Day::Once(2022, 9, 8)).only(&["EX"]),
            rule("La Bien Aparecida", Day::Once(2022, 9, 15)).only(&["CB"]),
            rule("Christmas Day (substitute day)", Day::Once(2022, 12, 26)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "EX", "MD", "MC", "ML", "NC", "RI"]),
            rule("St Stephen's Day", Day::Once(2022, 12, 26)).only(&["CT"]),
            // 2023: BOE-A-2022-16755.
            rule("New Year's Day (substitute day)", Day::Once(2023, 1, 2)).only(&["AN", "AR", "AS", "CL", "MC"]),
            rule("Epiphany", Day::Once(2023, 1, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CT", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Carnival Tuesday", Day::Once(2023, 2, 21)).only(&["EX"]),
            rule("Andalusia Day", Day::Once(2023, 2, 28)).only(&["AN"]),
            rule("Balearic Islands Day", Day::Once(2023, 3, 1)).only(&["IB"]),
            rule("St Joseph's Day (substitute day)", Day::Once(2023, 3, 20)).only(&["MD"]),
            rule("Holy Thursday", Day::Once(2023, 4, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI"]),
            rule("Easter Monday", Day::Once(2023, 4, 10)).only(&["IB", "CT", "NC", "PV", "RI", "VC"]),
            rule("Eid al-Fitr", Day::Once(2023, 4, 21)).only(&["ML"]),
            rule("St George's Day (Aragon Day) (substitute day)", Day::Once(2023, 4, 24)).only(&["AR"]),
            rule("Community of Madrid Day", Day::Once(2023, 5, 2)).only(&["MD"]),
            rule("Galician Literature Day", Day::Once(2023, 5, 17)).only(&["GA"]),
            rule("Canary Islands Day", Day::Once(2023, 5, 30)).only(&["CN"]),
            rule("Castilla-La Mancha Day", Day::Once(2023, 5, 31)).only(&["CM"]),
            rule("Corpus Christi", Day::Once(2023, 6, 8)).only(&["CM"]),
            rule("Region of Murcia Day", Day::Once(2023, 6, 9)).only(&["MC"]),
            rule("La Rioja Day", Day::Once(2023, 6, 9)).only(&["RI"]),
            rule("St John's Day", Day::Once(2023, 6, 24)).only(&["CT", "VC"]),
            rule("Eid al-Adha", Day::Once(2023, 6, 29)).only(&["CE", "ML"]),
            rule("St James' Day", Day::Once(2023, 7, 25)).only(&["CL", "GA", "NC", "PV"]),
            rule("Day of the Institutions of Cantabria", Day::Once(2023, 7, 28)).only(&["CB"]),
            rule("Our Lady of Africa", Day::Once(2023, 8, 5)).only(&["CE"]),
            rule("Ceuta Day", Day::Once(2023, 9, 2)).only(&["CE"]),
            rule("Asturias Day", Day::Once(2023, 9, 8)).only(&["AS"]),
            rule("Extremadura Day", Day::Once(2023, 9, 8)).only(&["EX"]),
            rule("National Day of Catalonia", Day::Once(2023, 9, 11)).only(&["CT"]),
            rule("La Bien Aparecida", Day::Once(2023, 9, 15)).only(&["CB"]),
            rule("Valencian Community Day", Day::Once(2023, 10, 9)).only(&["VC"]),
            rule("St Stephen's Day", Day::Once(2023, 12, 26)).only(&["CT"]),
            // 2024: BOE-A-2023-22014.
            rule("Epiphany", Day::Once(2024, 1, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CT", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Carnival Tuesday", Day::Once(2024, 2, 13)).only(&["EX"]),
            rule("Andalusia Day", Day::Once(2024, 2, 28)).only(&["AN"]),
            rule("Balearic Islands Day", Day::Once(2024, 3, 1)).only(&["IB"]),
            rule("St Joseph's Day", Day::Once(2024, 3, 19)).only(&["MC", "VC"]),
            rule("Holy Thursday", Day::Once(2024, 3, 28)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI"]),
            rule("Easter Monday", Day::Once(2024, 4, 1)).only(&["IB", "CB", "CT", "NC", "PV", "RI", "VC"]),
            rule("St George's Day (Aragon Day)", Day::Once(2024, 4, 23)).only(&["AR"]),
            rule("Castile and Leon Day", Day::Once(2024, 4, 23)).only(&["CL"]),
            rule("Community of Madrid Day", Day::Once(2024, 5, 2)).only(&["MD"]),
            rule("Galician Literature Day", Day::Once(2024, 5, 17)).only(&["GA"]),
            rule("Canary Islands Day", Day::Once(2024, 5, 30)).only(&["CN"]),
            rule("Corpus Christi", Day::Once(2024, 5, 30)).only(&["CM"]),
            rule("Castilla-La Mancha Day", Day::Once(2024, 5, 31)).only(&["CM"]),
            rule("La Rioja Day (substitute day)", Day::Once(2024, 6, 10)).only(&["RI"]),
            rule("Eid al-Adha", Day::Once(2024, 6, 17)).only(&["CE", "ML"]),
            rule("St John's Day", Day::Once(2024, 6, 24)).only(&["CT", "VC"]),
            rule("St James' Day", Day::Once(2024, 7, 25)).only(&["CB", "GA", "MD", "NC", "PV"]),
            rule("Our Lady of Africa", Day::Once(2024, 8, 5)).only(&["CE"]),
            rule("Asturias Day (substitute day)", Day::Once(2024, 9, 9)).only(&["AS"]),
            rule("National Day of Catalonia", Day::Once(2024, 9, 11)).only(&["CT"]),
            rule("Valencian Community Day", Day::Once(2024, 10, 9)).only(&["VC"]),
            rule("Immaculate Conception (substitute day)", Day::Once(2024, 12, 9)).only(&["AN", "AR", "AS", "CL", "EX", "MC", "ML"]),
            rule("St Stephen's Day", Day::Once(2024, 12, 26)).only(&["CT"]),
            // 2025: BOE-A-2024-21316.
            rule("Epiphany", Day::Once(2025, 1, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CT", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Andalusia Day", Day::Once(2025, 2, 28)).only(&["AN"]),
            rule("Balearic Islands Day", Day::Once(2025, 3, 1)).only(&["IB"]),
            rule("St Joseph's Day", Day::Once(2025, 3, 19)).only(&["MC", "VC"]),
            rule("Eid al-Fitr", Day::Once(2025, 3, 31)).only(&["ML"]),
            rule("Holy Thursday", Day::Once(2025, 4, 17)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI"]),
            rule("Easter Monday", Day::Once(2025, 4, 21)).only(&["CT", "NC", "PV", "RI", "VC"]),
            rule("St George's Day (Aragon Day)", Day::Once(2025, 4, 23)).only(&["AR"]),
            rule("Castile and Leon Day", Day::Once(2025, 4, 23)).only(&["CL"]),
            rule("Community of Madrid Day", Day::Once(2025, 5, 2)).only(&["MD"]),
            rule("Galician Literature Day", Day::Once(2025, 5, 17)).only(&["GA"]),
            rule("Canary Islands Day", Day::Once(2025, 5, 30)).only(&["CN"]),
            rule("Castilla-La Mancha Day", Day::Once(2025, 5, 31)).only(&["CM"]),
            rule("Eid al-Adha", Day::Once(2025, 6, 6)).only(&["CE", "ML"]),
            rule("La Rioja Day", Day::Once(2025, 6, 9)).only(&["RI"]),
            rule("Region of Murcia Day", Day::Once(2025, 6, 9)).only(&["MC"]),
            rule("Corpus Christi", Day::Once(2025, 6, 19)).only(&["CM"]),
            rule("St John's Day", Day::Once(2025, 6, 24)).only(&["CT", "VC"]),
            rule("St James' Day", Day::Once(2025, 7, 25)).only(&["GA", "MD", "NC", "PV"]),
            rule("Day of the Institutions of Cantabria", Day::Once(2025, 7, 28)).only(&["CB"]),
            rule("Our Lady of Africa", Day::Once(2025, 8, 5)).only(&["CE"]),
            rule("Asturias Day", Day::Once(2025, 9, 8)).only(&["AS"]),
            rule("Extremadura Day", Day::Once(2025, 9, 8)).only(&["EX"]),
            rule("National Day of Catalonia", Day::Once(2025, 9, 11)).only(&["CT"]),
            rule("La Bien Aparecida", Day::Once(2025, 9, 15)).only(&["CB"]),
            rule("Valencian Community Day", Day::Once(2025, 10, 9)).only(&["VC"]),
            rule("National Day of Spain (substitute day)", Day::Once(2025, 10, 13)).only(&["AN", "AR", "AS", "CL", "EX"]),
            rule("St Stephen's Day", Day::Once(2025, 12, 26)).only(&["IB", "CT"]),
            // 2026: BOE-A-2025-21667.
            rule("Epiphany", Day::Once(2026, 1, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CT", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Andalusia Day", Day::Once(2026, 2, 28)).only(&["AN"]),
            rule("Balearic Islands Day (substitute day)", Day::Once(2026, 3, 2)).only(&["IB"]),
            rule("St Joseph's Day", Day::Once(2026, 3, 19)).only(&["GA", "MC", "NC", "PV", "VC"]),
            rule("Eid al-Fitr", Day::Once(2026, 3, 20)).only(&["ML"]),
            rule("Holy Thursday", Day::Once(2026, 4, 2)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI"]),
            rule("Easter Monday", Day::Once(2026, 4, 6)).only(&["IB", "CM", "CT", "NC", "PV", "RI", "VC"]),
            rule("St George's Day (Aragon Day)", Day::Once(2026, 4, 23)).only(&["AR"]),
            rule("Castile and Leon Day", Day::Once(2026, 4, 23)).only(&["CL"]),
            rule("Community of Madrid Day", Day::Once(2026, 5, 2)).only(&["MD"]),
            rule("Eid al-Adha", Day::Once(2026, 5, 27)).only(&["CE", "ML"]),
            rule("Canary Islands Day", Day::Once(2026, 5, 30)).only(&["CN"]),
            rule("Corpus Christi", Day::Once(2026, 6, 4)).only(&["CM"]),
            rule("Region of Murcia Day", Day::Once(2026, 6, 9)).only(&["MC"]),
            rule("La Rioja Day", Day::Once(2026, 6, 9)).only(&["RI"]),
            rule("St John's Day", Day::Once(2026, 6, 24)).only(&["CT", "GA", "VC"]),
            rule("St James' Day", Day::Once(2026, 7, 25)).only(&["GA", "PV"]),
            rule("Day of the Institutions of Cantabria", Day::Once(2026, 7, 28)).only(&["CB"]),
            rule("Our Lady of Africa", Day::Once(2026, 8, 5)).only(&["CE"]),
            rule("Ceuta Day", Day::Once(2026, 9, 2)).only(&["CE"]),
            rule("Asturias Day", Day::Once(2026, 9, 8)).only(&["AS"]),
            rule("Extremadura Day", Day::Once(2026, 9, 8)).only(&["EX"]),
            rule("National Day of Catalonia", Day::Once(2026, 9, 11)).only(&["CT"]),
            rule("La Bien Aparecida", Day::Once(2026, 9, 15)).only(&["CB"]),
            rule("Valencian Community Day", Day::Once(2026, 10, 9)).only(&["VC"]),
            rule("All Saints' Day (substitute day)", Day::Once(2026, 11, 2)).only(&["AN", "AR", "AS", "CN", "CL", "CM", "EX", "MD", "NC"]),
            rule("Constitution Day (substitute day)", Day::Once(2026, 12, 7)).only(&["AN", "AR", "AS", "CB", "CL", "EX", "MD", "MC", "ML", "RI"]),
            rule("St Stephen's Day", Day::Once(2026, 12, 26)).only(&["IB", "CT"]),
            // 2027: BOE-A-2026-21254.
            rule("Epiphany", Day::Once(2027, 1, 6)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CT", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI", "VC"]),
            rule("Andalusia Day", Day::Once(2027, 3, 1)).only(&["AN"]),
            rule("Balearic Islands Day", Day::Once(2027, 3, 1)).only(&["IB"]),
            rule("Eid al-Fitr", Day::Once(2027, 3, 10)).only(&["ML"]),
            rule("St Joseph's Day", Day::Once(2027, 3, 19)).only(&["GA", "MD", "MC", "NC", "VC"]),
            rule("Holy Thursday", Day::Once(2027, 3, 25)).only(&["AN", "AR", "AS", "IB", "CN", "CB", "CL", "CM", "CE", "EX", "GA", "MD", "MC", "ML", "NC", "PV", "RI"]),
            rule("Easter Monday", Day::Once(2027, 3, 29)).only(&["IB", "CT", "NC", "PV", "RI", "VC"]),
            rule("St George's Day (Aragon Day)", Day::Once(2027, 4, 23)).only(&["AR"]),
            rule("Castile and Leon Day", Day::Once(2027, 4, 23)).only(&["CL"]),
            rule("Galician Literature Day", Day::Once(2027, 5, 17)).only(&["GA"]),
            rule("Eid al-Adha", Day::Once(2027, 5, 17)).only(&["CE", "ML"]),
            rule("Corpus Christi", Day::Once(2027, 5, 27)).only(&["CM"]),
            rule("Castilla-La Mancha Day", Day::Once(2027, 5, 31)).only(&["CM"]),
            rule("Region of Murcia Day", Day::Once(2027, 6, 9)).only(&["MC"]),
            rule("La Rioja Day", Day::Once(2027, 6, 9)).only(&["RI"]),
            rule("St John's Day", Day::Once(2027, 6, 24)).only(&["CT"]),
            rule("Day of the Institutions of Cantabria", Day::Once(2027, 7, 28)).only(&["CB"]),
            rule("Our Lady of Africa", Day::Once(2027, 8, 5)).only(&["CE"]),
            rule("Assumption Day (substitute day)", Day::Once(2027, 8, 16)).only(&["AN", "AR", "AS", "CN", "CL", "MD"]),
            rule("Asturias Day", Day::Once(2027, 9, 8)).only(&["AS"]),
            rule("Extremadura Day", Day::Once(2027, 9, 8)).only(&["EX"]),
            rule("National Day of Catalonia", Day::Once(2027, 9, 11)).only(&["CT"]),
            rule("La Bien Aparecida", Day::Once(2027, 9, 15)).only(&["CB"]),
            rule("Anniversary of the First Basque Government", Day::Once(2027, 10, 7)).only(&["PV"]),
            rule("Valencian Community Day", Day::Once(2027, 10, 9)).only(&["VC"]),
            rule("Assumption Day (substitute day)", Day::Once(2027, 10, 11)).only(&["EX"]),
        ],
    },
    // The Organisation of Working Time Act 1997, Schedule 2, as amended
    // (St Brigid's Day from 2023; 18 March 2022 once). A day on a weekend
    // is not moved: the Act gives an employee another benefit instead.
    Country {
        code: "IE",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("St Brigid's Day", Day::FridayOrFirstMonday(2, 1)).from(2023),
            rule("St Patrick's Day", Day::Fixed(3, 17)),
            rule("Day of Remembrance and Recognition", Day::Once(2022, 3, 18)),
            rule("Easter Monday", Day::Easter(1)),
            rule("May Day", Day::Nth(5, MON, 1)),
            rule("June Bank Holiday", Day::Nth(6, MON, 1)),
            rule("August Bank Holiday", Day::Nth(8, MON, 1)),
            rule("October Bank Holiday", Day::Nth(10, MON, -1)),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("St Stephen's Day", Day::Fixed(12, 26)),
        ],
    },
    // Legge 260/1949 as amended (by Legge 54/1977 and DPR 792/1985), Legge
    // 336/2000 (2 June again from 2001), Legge 151/2025 (4 October from
    // 2026), and the law of 2011 for 17 March 2011.
    Country {
        code: "IT",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Epiphany", Day::Fixed(1, 6)),
            rule("150th anniversary of the Unification of Italy", Day::Once(2011, 3, 17)),
            rule("Easter Sunday", Day::Easter(0)),
            rule("Easter Monday", Day::Easter(1)),
            rule("Liberation Day", Day::Fixed(4, 25)),
            rule("Labour Day", Day::Fixed(5, 1)),
            rule("Republic Day", Day::Nth(6, SUN, 1)).to(2000),
            rule("Republic Day", Day::Fixed(6, 2)).from(2001),
            rule("Assumption Day", Day::Fixed(8, 15)),
            rule("St Francis of Assisi", Day::Fixed(10, 4)).from(2026),
            rule("All Saints' Day", Day::Fixed(11, 1)),
            rule("Immaculate Conception", Day::Fixed(12, 8)),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("St Stephen's Day", Day::Fixed(12, 26)),
        ],
    },
    // The Act on National Holidays (Law 178 of 1948) as amended: Showa
    // Day and Greenery Day's move in 2007, the Happy Monday laws of 1998
    // and 2001, Mountain Day from 2016, the Emperor's Birthday of the
    // reign, the special laws of 2018 and 2020 for 2019 and for the Tokyo
    // Olympics' days in 2020 and 2021. The citizens' holiday (art. 3(3))
    // is worked out in [`holidays`].
    Country {
        code: "JP",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)).moved(Moved::Japan),
            rule("Coming of Age Day", Day::Nth(1, MON, 2)),
            rule("National Foundation Day", Day::Fixed(2, 11)).moved(Moved::Japan),
            rule("The Emperor's Birthday", Day::Fixed(2, 23)).moved(Moved::Japan).from(2020),
            rule("Vernal Equinox Day", Day::Equinox(true)).moved(Moved::Japan),
            rule("Greenery Day", Day::Fixed(4, 29)).moved(Moved::Japan).to(2006),
            rule("Showa Day", Day::Fixed(4, 29)).moved(Moved::Japan).from(2007),
            rule("Enthronement Day", Day::Once(2019, 5, 1)),
            rule("Constitution Memorial Day", Day::Fixed(5, 3)).moved(Moved::Japan),
            rule("Greenery Day", Day::Fixed(5, 4)).moved(Moved::Japan).from(2007),
            rule("Children's Day", Day::Fixed(5, 5)).moved(Moved::Japan),
            rule("Marine Day", Day::Fixed(7, 20)).moved(Moved::Japan).to(2002),
            rule("Marine Day", Day::Nth(7, MON, 3)).from(2003).not_in(&[2020, 2021]),
            rule("Marine Day", Day::Once(2020, 7, 23)),
            rule("Marine Day", Day::Once(2021, 7, 22)),
            rule("Sports Day", Day::Once(2020, 7, 24)),
            rule("Sports Day", Day::Once(2021, 7, 23)),
            rule("Mountain Day", Day::Fixed(8, 11)).moved(Moved::Japan).from(2016).not_in(&[2020, 2021]),
            rule("Mountain Day", Day::Once(2020, 8, 10)),
            rule("Mountain Day", Day::Once(2021, 8, 8)).moved(Moved::Japan),
            rule("Respect for the Aged Day", Day::Fixed(9, 15)).moved(Moved::Japan).to(2002),
            rule("Respect for the Aged Day", Day::Nth(9, MON, 3)).from(2003),
            rule("Autumnal Equinox Day", Day::Equinox(false)).moved(Moved::Japan),
            rule("Health and Sports Day", Day::Nth(10, MON, 2)).to(2019),
            rule("Sports Day", Day::Nth(10, MON, 2)).from(2022),
            rule("Enthronement Ceremony Day", Day::Once(2019, 10, 22)),
            rule("Culture Day", Day::Fixed(11, 3)).moved(Moved::Japan),
            rule("Labour Thanksgiving Day", Day::Fixed(11, 23)).moved(Moved::Japan),
            rule("The Emperor's Birthday", Day::Fixed(12, 23)).moved(Moved::Japan).to(2018),
        ],
    },
    // The Algemene termijnenwet, art. 3 (King's Day from 2014, Queen's
    // Day before; on a Sunday the Saturday before).
    Country {
        code: "NL",
        first: FIRST_YEAR,
        rules: &[
            rule("New Year's Day", Day::Fixed(1, 1)),
            rule("Easter Monday", Day::Easter(1)),
            rule("Queen's Day", Day::SaturdayIfSunday(4, 30)).to(2013),
            rule("King's Day", Day::SaturdayIfSunday(4, 27)).from(2014),
            rule("Liberation Day", Day::Fixed(5, 5)),
            rule("Ascension Day", Day::Easter(39)),
            rule("Whit Monday", Day::Easter(50)),
            rule("Christmas Day", Day::Fixed(12, 25)),
            rule("Second Day of Christmas", Day::Fixed(12, 26)),
        ],
    },
];

/// Western Easter Sunday of `year` (the Gregorian computus).
pub fn easter(year: i64) -> Date {
    let a = year % 19;
    let (b, c) = (year / 100, year % 100);
    let (d, e) = (b / 4, b % 4);
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    Date::new(year, n / 31, n % 31 + 1).expect("Easter is a date")
}

/// Orthodox Easter Sunday of `year` (the Julian computus), as a Gregorian
/// date.
pub fn orthodox_easter(year: i64) -> Date {
    let (a, b, c) = (year % 4, year % 7, year % 19);
    let d = (19 * c + 15) % 30;
    let e = (2 * a + 4 * b - d + 34) % 7;
    let n = d + e + 114;
    // The Julian date's numbers, then the calendars' distance that spring.
    let julian = Date::new(year, n / 31, n % 31 + 1).expect("a date");
    julian.add_days(year / 100 - year / 400 - 2)
}

/// The day of the month of Japan's March (`march`) or September
/// equinox day in `year`: the formula the equinox is worked out by in
/// civil use, int(base + 0.242194 (y - 1980) - int((y - 1980) / 4)) with
/// base 20.8431 (March) or 23.2488 (September), in whole millionths.
/// Valid from 1980 to 2099; None outside.
pub fn equinox_day(year: i64, march: bool) -> Option<i64> {
    if !(1980..=2099).contains(&year) {
        return None;
    }
    let y = year - 1980;
    let base = if march { 20_843_100 } else { 23_248_800 };
    Some((base + 242_194 * y) / 1_000_000 - y / 4)
}

/// Whether a region's part ("BY-AUG") is one of a rule's `only` entries:
/// the entry itself or a part of it ("BY"); the country's own list (no
/// part) only for [`NATIONAL`].
fn part_in(part: Option<&str>, only: &[&str]) -> bool {
    let Some(part) = part else { return only.contains(&NATIONAL) };
    only.iter().filter(|o| !o.is_empty()).any(|o| {
        part.eq_ignore_ascii_case(o) || (part.len() > o.len() && part.as_bytes()[o.len()] == b'-' && part[..o.len()].eq_ignore_ascii_case(o))
    })
}

impl Day {
    fn date(self, year: i64) -> Option<Date> {
        match self {
            Day::Fixed(month, day) => Date::new(year, month, day),
            Day::Nth(month, weekday, n) => {
                let first = Date::new(year, month, 1)?;
                if n < 0 {
                    let last = first.last_of_month();
                    Some(last.add_days(-((last.weekday() as i64 - weekday as i64).rem_euclid(7))))
                } else {
                    Some(first.add_days((weekday as i64 - first.weekday() as i64).rem_euclid(7) + 7 * (n - 1)))
                }
            }
            Day::Easter(days) => Some(easter(year).add_days(days)),
            Day::Orthodox(days) => Some(orthodox_easter(year).add_days(days)),
            Day::Before(month, day, weekday) => {
                let date = Date::new(year, month, day)?.add_days(-1);
                Some(date.add_days(-((date.weekday() as i64 - weekday as i64).rem_euclid(7))))
            }
            Day::Once(y, month, day) => (y == year).then(|| Date::new(y, month, day)).flatten(),
            Day::NthPlus(month, weekday, n, days) => Some(Day::Nth(month, weekday, n).date(year)?.add_days(days)),
            Day::FridayOrFirstMonday(month, day) => {
                let date = Date::new(year, month, day)?;
                if date.weekday() == 5 {
                    Some(date)
                } else {
                    Day::Nth(month, MON, 1).date(year)
                }
            }
            Day::SaturdayIfSunday(month, day) => {
                let date = Date::new(year, month, day)?;
                Some(if date.weekday() == SUNDAY { date.add_days(-1) } else { date })
            }
            Day::Equinox(march) => {
                let day = equinox_day(year, march)?;
                Date::new(year, if march { 3 } else { 9 }, day)
            }
            Day::OnOrAfter(month, day, weekday) => {
                let date = Date::new(year, month, day)?;
                Some(date.add_days((weekday as i64 - date.weekday() as i64).rem_euclid(7)))
            }
            Day::OnlyOn(month, day, weekday) => Date::new(year, month, day).filter(|d| d.weekday() == weekday),
            Day::UnlessAfter(month, day, before) => {
                Date::new(year, month, day).filter(|d| !before.contains(&d.add_days(-1).weekday()))
            }
            Day::GreekLabourDay => {
                let may = Date::new(year, 5, 1)?;
                let easter = orthodox_easter(year);
                Some(if (-6..=1).contains(&(may.days() - easter.days())) {
                    easter.add_days(2)
                } else if may.weekday() == SUNDAY {
                    may.add_days(1)
                } else {
                    may
                })
            }
            Day::NaefelserFahrt => {
                let first = Day::Nth(4, THU, 1).date(year)?;
                Some(if first == easter(year).add_days(-3) { first.add_days(7) } else { first })
            }
        }
    }
}

/// A holiday.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holiday {
    pub date: Date,
    /// "Christmas Day", "Christmas Day (substitute day)".
    pub name: String,
}

/// A region by its code (any case).
pub fn region(code: &str) -> Option<&'static Region> {
    REGIONS.iter().find(|r| r.code.eq_ignore_ascii_case(code))
}

/// The region to show for a country (ISO 3166, "PL"; the user's region, or
/// their time zone's) until they choose one: the country's own list, or
/// for the UK England and Wales', for Switzerland (whose days are all
/// cantonal) Zurich's. None for a country with no rules here.
pub fn region_of_country(country: &str) -> Option<&'static str> {
    if country.eq_ignore_ascii_case("GB") {
        return Some("GB-EAW");
    }
    if country.eq_ignore_ascii_case("CH") {
        return Some("CH-ZH");
    }
    region(country).map(|r| r.code)
}

/// The holidays of `year` as written, before any moves off a weekend.
fn kept(country: &Country, part: Option<&str>, year: i64) -> Vec<(Date, &'static Rule)> {
    let mut out: Vec<(Date, &'static Rule)> = Vec::new();
    let rules: &'static [Rule] = country.rules;
    for rule in rules {
        if year < rule.from.max(FIRST_YEAR) || year > rule.to || rule.not_in.contains(&year) {
            continue;
        }
        if !rule.only.is_empty() && !part_in(part, rule.only) {
            continue;
        }
        let Some(date) = rule.day.date(year) else { continue };
        // One day named twice (Reformation Day in 2017 where it is a
        // holiday every year): once.
        if !out.iter().any(|(d, r)| *d == date && r.name == rule.name) {
            out.push((date, rule));
        }
    }
    out
}

/// The public holidays of `region` (a code of [`REGIONS`]) in `year`, by
/// date: each on its day, and the day it is kept on instead when it falls
/// on a weekend ("Christmas Day (substitute day)"), which may be in the
/// year before (the US's New Year's Day of a Saturday: Friday 31
/// December). None before [`FIRST_YEAR`], or for a region not known.
pub fn holidays(region_code: &str, year: i64) -> Vec<Holiday> {
    let Some(region) = region(region_code) else { return Vec::new() };
    let (country, part) = match region.code.split_once('-') {
        Some((country, part)) => (country, Some(part)),
        None => (region.code, None),
    };
    let Some(country) = COUNTRIES.iter().find(|c| c.code == country) else { return Vec::new() };
    if year < country.first {
        return Vec::new();
    }
    let mut out = Vec::new();
    // The years either side: their moved days can fall in this one.
    for y in year - 1..=year + 1 {
        let days = kept(country, part, y);
        let mut taken: Vec<Date> = days.iter().map(|(d, _)| *d).collect();
        let weekend = |d: Date| matches!(d.weekday(), SATURDAY | SUNDAY);
        for &(date, rule) in &days {
            out.push(Holiday { date, name: rule.name.into() });
            if !weekend(date) {
                continue;
            }
            match rule.moved {
                Moved::Stays => {}
                Moved::Observed => {
                    let to = if date.weekday() == SATURDAY { date.add_days(-1) } else { date.add_days(1) };
                    out.push(Holiday { date: to, name: format!("{} (observed)", rule.name) });
                }
                Moved::Substitute => {
                    let mut to = date.add_days(1);
                    while weekend(to) || taken.contains(&to) {
                        to = to.add_days(1);
                    }
                    taken.push(to);
                    out.push(Holiday { date: to, name: format!("{} (substitute day)", rule.name) });
                }
                Moved::Sunday => {
                    if date.weekday() == SUNDAY {
                        out.push(Holiday { date: date.add_days(1), name: format!("{} (substitute day)", rule.name) });
                    }
                }
                Moved::Japan => {
                    if date.weekday() != SUNDAY {
                        continue;
                    }
                    let mut to = date.add_days(1);
                    if y >= 2007 {
                        while taken.contains(&to) {
                            to = to.add_days(1);
                        }
                    } else if taken.contains(&to) {
                        continue;
                    }
                    taken.push(to);
                    out.push(Holiday { date: to, name: "Substitute holiday".into() });
                }
            }
        }
        if country.code == "JP" {
            out.extend(citizens_holidays(&days, &taken, y));
        }
    }
    out.retain(|h| h.date.year == year && year >= FIRST_YEAR);
    out.sort_by_key(|h| h.date);
    out
}

/// Japan's citizens' holidays (Act on National Holidays, art. 3(3)): a
/// day that is not a holiday between two national holidays (`days`) is
/// one (September 2026's 22nd, between Respect for the Aged Day and the
/// equinox). Before 2007 the act left out Sundays and substitute
/// holidays (`taken` holds the year's holidays and substitutes).
fn citizens_holidays(days: &[(Date, &'static Rule)], taken: &[Date], year: i64) -> Vec<Holiday> {
    let national = |d: Date| days.iter().any(|(x, _)| *x == d);
    days.iter()
        .map(|(d, _)| d.add_days(1))
        .filter(|&d| !national(d) && national(d.add_days(1)))
        .filter(|&d| year >= 2007 || (d.weekday() != SUNDAY && !taken.contains(&d)))
        .map(|date| Holiday { date, name: "Citizens' Holiday".into() })
        .collect()
}

/// The holidays on `date` in `region`, their names joined ("Christmas
/// Day"), or None for a working day.
pub fn on(region: &str, date: Date) -> Option<String> {
    let names: Vec<String> = holidays(region, date.year).into_iter().filter(|h| h.date == date).map(|h| h.name).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn d(year: i64, month: i64, day: i64) -> Date {
        Date::new(year, month, day).unwrap()
    }

    fn list(region: &str, year: i64) -> Vec<(i64, i64, String)> {
        holidays(region, year).into_iter().map(|h| (h.date.month, h.date.day, h.name)).collect()
    }

    fn named(region: &str, year: i64, name: &str) -> Vec<Date> {
        holidays(region, year).into_iter().filter(|h| h.name == name).map(|h| h.date).collect()
    }

    #[test]
    fn easter_western_and_orthodox_2026_to_2030() {
        let western: Vec<Date> = (2026..=2030).map(easter).collect();
        assert_eq!(western, [d(2026, 4, 5), d(2027, 3, 28), d(2028, 4, 16), d(2029, 4, 1), d(2030, 4, 21)]);
        let orthodox: Vec<Date> = (2026..=2030).map(orthodox_easter).collect();
        assert_eq!(orthodox, [d(2026, 4, 12), d(2027, 5, 2), d(2028, 4, 16), d(2029, 4, 8), d(2030, 4, 28)]);
        // Earliest and latest a Western Easter can be; a century year's
        // Julian distance (13 days from 1900 to 2099, 14 in 2100).
        assert_eq!((easter(2285), easter(2038)), (d(2285, 3, 22), d(2038, 4, 25)));
        assert_eq!((orthodox_easter(2000), orthodox_easter(2100)), (d(2000, 4, 30), d(2100, 5, 2)));
        for y in 2000..2100 {
            assert_eq!(easter(y).weekday(), SUNDAY, "{y}");
            assert_eq!(orthodox_easter(y).weekday(), SUNDAY, "{y}");
            assert!(orthodox_easter(y) >= easter(y), "{y}");
        }
    }

    #[test]
    fn the_us_keeps_a_weekend_holiday_on_the_friday_or_monday() {
        let us = list("US", 2026);
        let names: Vec<&str> = us.iter().map(|h| h.2.as_str()).collect();
        assert_eq!(
            names,
            [
                "New Year's Day",
                "Birthday of Martin Luther King, Jr.",
                "Washington's Birthday",
                "Memorial Day",
                "Juneteenth National Independence Day",
                "Independence Day (observed)",
                "Independence Day",
                "Labor Day",
                "Columbus Day",
                "Veterans Day",
                "Thanksgiving Day",
                "Christmas Day"
            ]
        );
        // 2026: the nth Mondays and Thursday, and 4 July a Saturday.
        assert_eq!(named("US", 2026, "Birthday of Martin Luther King, Jr."), [d(2026, 1, 19)]);
        assert_eq!(named("US", 2026, "Washington's Birthday"), [d(2026, 2, 16)]);
        assert_eq!(named("US", 2026, "Memorial Day"), [d(2026, 5, 25)]);
        assert_eq!(named("US", 2026, "Labor Day"), [d(2026, 9, 7)]);
        assert_eq!(named("US", 2026, "Columbus Day"), [d(2026, 10, 12)]);
        assert_eq!(named("US", 2026, "Thanksgiving Day"), [d(2026, 11, 26)]);
        assert_eq!(named("US", 2026, "Independence Day (observed)"), [d(2026, 7, 3)]);
        // A Sunday's on the Monday: Christmas 2022.
        assert_eq!(named("US", 2022, "Christmas Day (observed)"), [d(2022, 12, 26)]);
        // New Year's Day 2022 was a Saturday: kept on Friday 31 December
        // 2021, in the year before.
        assert_eq!(named("US", 2021, "New Year's Day (observed)"), [d(2021, 12, 31)]);
        assert!(named("US", 2022, "New Year's Day (observed)").is_empty());
        // Juneteenth from 2021.
        assert!(named("US", 2020, "Juneteenth National Independence Day").is_empty());
        assert_eq!(named("US", 2021, "Juneteenth National Independence Day (observed)"), [d(2021, 6, 18)]);
    }

    #[test]
    fn the_uk_gives_substitute_days_and_its_nations_differ() {
        // 2027: Christmas on a Saturday, Boxing Day on a Sunday.
        assert_eq!(named("GB-EAW", 2027, "Christmas Day (substitute day)"), [d(2027, 12, 27)]);
        assert_eq!(named("GB-EAW", 2027, "Boxing Day (substitute day)"), [d(2027, 12, 28)]);
        // 2022: Christmas on a Sunday, Boxing Day on the Monday itself.
        assert_eq!(named("GB-EAW", 2022, "Christmas Day (substitute day)"), [d(2022, 12, 27)]);
        // 2026 in England and Wales.
        let eaw: Vec<(i64, i64, String)> = list("GB-EAW", 2026);
        let want = [
            (1, 1, "New Year's Day"),
            (4, 3, "Good Friday"),
            (4, 6, "Easter Monday"),
            (5, 4, "Early May bank holiday"),
            (5, 25, "Spring bank holiday"),
            (8, 31, "Summer bank holiday"),
            (12, 25, "Christmas Day"),
            (12, 26, "Boxing Day"),
            (12, 28, "Boxing Day (substitute day)"),
        ];
        assert_eq!(eaw, want.map(|(m, d, n)| (m, d, n.to_string())));
        // Scotland: 2 January, no Easter Monday, summer in early August,
        // St Andrew's Day (on a Monday in 2026; a Saturday in 2024, so
        // Monday 2 December).
        let sct = list("GB-SCT", 2026);
        assert!(sct.contains(&(1, 2, "2 January".into())) && !sct.iter().any(|h| h.2 == "Easter Monday"));
        assert_eq!(named("GB-SCT", 2026, "Summer bank holiday"), [d(2026, 8, 3)]);
        assert_eq!(named("GB-SCT", 2024, "St Andrew's Day (substitute day)"), [d(2024, 12, 2)]);
        // New Year's Day on a Saturday (2022): Monday 3rd in England, and
        // in Scotland 2 January (a Sunday) moves on to Tuesday 4th.
        assert_eq!(named("GB-EAW", 2022, "New Year's Day (substitute day)"), [d(2022, 1, 3)]);
        assert_eq!(named("GB-SCT", 2022, "2 January (substitute day)"), [d(2022, 1, 4)]);
        // Northern Ireland: St Patrick's Day and the Boyne (12 July 2026 a
        // Sunday: Monday 13th).
        assert_eq!(named("GB-NIR", 2026, "Battle of the Boyne (substitute day)"), [d(2026, 7, 13)]);
        assert_eq!(named("GB-NIR", 2026, "St Patrick's Day"), [d(2026, 3, 17)]);
        // The years the royal proclamations moved or added days.
        assert_eq!(named("GB-EAW", 2022, "Spring bank holiday"), [d(2022, 6, 2)]);
        assert_eq!(named("GB-SCT", 2022, "Platinum Jubilee"), [d(2022, 6, 3)]);
        assert_eq!(named("GB-EAW", 2020, "Early May bank holiday (VE day)"), [d(2020, 5, 8)]);
        assert!(named("GB-EAW", 2020, "Early May bank holiday").is_empty());
        assert_eq!(named("GB-NIR", 2023, "Coronation of King Charles III"), [d(2023, 5, 8)]);
    }

    #[test]
    fn germany_has_national_days_and_each_states_own() {
        let national: Vec<String> = list("DE", 2026).into_iter().map(|h| format!("{}-{} {}", h.0, h.1, h.2)).collect();
        assert_eq!(
            national,
            ["1-1 New Year's Day", "4-3 Good Friday", "4-6 Easter Monday", "5-1 Labour Day", "5-14 Ascension Day", "5-25 Whit Monday", "10-3 German Unity Day", "12-25 Christmas Day", "12-26 Second Day of Christmas"]
        );
        // No day moves off a weekend.
        assert!(!list("DE-BY", 2027).iter().any(|h| h.2.contains('(')));
        assert_eq!(named("DE-BY", 2026, "Corpus Christi"), [d(2026, 6, 4)]);
        assert_eq!(named("DE-BY", 2026, "Epiphany"), [d(2026, 1, 6)]);
        assert!(named("DE-BE", 2026, "Corpus Christi").is_empty());
        assert_eq!(named("DE-BE", 2026, "International Women's Day"), [d(2026, 3, 8)]);
        assert!(named("DE-BE", 2018, "International Women's Day").is_empty(), "from 2019");
        assert_eq!(named("DE-BE", 2025, "Day of Liberation"), [d(2025, 5, 8)]);
        assert_eq!(named("DE-BB", 2026, "Easter Sunday"), [d(2026, 4, 5)]);
        // The Wednesday before 23 November: 18 November 2026, 22 November
        // 2028 (the 23rd a Thursday), 16 November 2022 (a Wednesday).
        assert_eq!(named("DE-SN", 2026, "Day of Repentance and Prayer"), [d(2026, 11, 18)]);
        assert_eq!(named("DE-SN", 2028, "Day of Repentance and Prayer"), [d(2028, 11, 22)]);
        assert_eq!(named("DE-SN", 2022, "Day of Repentance and Prayer"), [d(2022, 11, 16)]);
        // Reformation Day: the north from 2018, everywhere in 2017, once.
        assert!(named("DE-HH", 2016, "Reformation Day").is_empty());
        assert_eq!(named("DE-BY", 2017, "Reformation Day"), [d(2017, 10, 31)]);
        assert_eq!(named("DE-SN", 2017, "Reformation Day"), [d(2017, 10, 31)]);
        assert_eq!(named("DE-HH", 2026, "Reformation Day"), [d(2026, 10, 31)]);
        assert_eq!(named("DE-TH", 2026, "World Children's Day"), [d(2026, 9, 20)]);
    }

    #[test]
    fn poland_france_and_greece() {
        let pl: Vec<String> = list("PL", 2026).into_iter().map(|h| format!("{}-{} {}", h.0, h.1, h.2)).collect();
        assert_eq!(
            pl,
            [
                "1-1 New Year's Day",
                "1-6 Epiphany",
                "4-5 Easter Sunday",
                "4-6 Easter Monday",
                "5-1 Labour Day",
                "5-3 Constitution Day",
                "5-24 Whit Sunday",
                "6-4 Corpus Christi",
                "8-15 Assumption Day",
                "11-1 All Saints' Day",
                "11-11 Independence Day",
                "12-24 Christmas Eve",
                "12-25 Christmas Day",
                "12-26 Second Day of Christmas"
            ]
        );
        assert!(named("PL", 2024, "Christmas Eve").is_empty(), "a holiday from 2025");
        assert!(named("PL", 2010, "Epiphany").is_empty(), "a holiday from 2011");
        assert_eq!(named("PL", 2018, "Independence Day centenary"), [d(2018, 11, 12)]);
        assert_eq!(named("FR", 2027, "Ascension Day"), [d(2027, 5, 6)]);
        assert_eq!(named("FR", 2027, "Whit Monday"), [d(2027, 5, 17)]);
        assert_eq!(list("FR", 2026).len(), 11);
        // Greece counts from Orthodox Easter (12 April 2026).
        assert_eq!(named("GR", 2026, "Clean Monday"), [d(2026, 2, 23)]);
        assert_eq!(named("GR", 2026, "Good Friday"), [d(2026, 4, 10)]);
        assert_eq!(named("GR", 2026, "Whit Monday"), [d(2026, 6, 1)]);
        assert_eq!(named("GR", 2027, "Easter Monday"), [d(2027, 5, 3)]);
    }

    fn dated(region: &str, year: i64) -> Vec<String> {
        list(region, year).into_iter().map(|h| format!("{}-{} {}", h.0, h.1, h.2)).collect()
    }

    #[test]
    fn a_part_of_a_region_takes_its_own_rules_and_its_regions() {
        assert!(part_in(Some("BY-AUG"), &["BY"]));
        assert!(part_in(Some("by-aug"), &["BY-AUG"]));
        assert!(!part_in(Some("BY"), &["BY-AUG"]));
        assert!(!part_in(Some("BYX"), &["BY"]));
        assert!(!part_in(None, &["BY"]));
        assert!(part_in(None, &[NATIONAL, "ON"]));
        assert!(!part_in(Some("ON"), &[NATIONAL]));
        // Augsburg: Bavaria's days, the Peace Festival and Assumption Day.
        assert_eq!(named("DE-BY-AUG", 2026, "Peace Festival"), [d(2026, 8, 8)]);
        assert_eq!(named("DE-BY-AUG", 2026, "Assumption Day"), [d(2026, 8, 15)]);
        assert_eq!(named("DE-BY-AUG", 2026, "Corpus Christi"), [d(2026, 6, 4)]);
        assert_eq!(named("DE-BY-AUG", 2026, "Epiphany"), [d(2026, 1, 6)]);
        assert!(named("DE-BY", 2026, "Assumption Day").is_empty());
        assert_eq!(named("DE-BY-CATH", 2026, "Assumption Day"), [d(2026, 8, 15)]);
        assert!(named("DE-BY-CATH", 2026, "Peace Festival").is_empty());
        // Corpus Christi in parts of Saxony and Thuringia only.
        assert!(named("DE-SN", 2026, "Corpus Christi").is_empty());
        assert_eq!(named("DE-SN-CC", 2026, "Corpus Christi"), [d(2026, 6, 4)]);
        assert_eq!(named("DE-SN-CC", 2026, "Day of Repentance and Prayer"), [d(2026, 11, 18)]);
        assert_eq!(named("DE-TH-CC", 2027, "Corpus Christi"), [d(2027, 5, 27)]);
        assert_eq!(named("DE-TH-CC", 2027, "World Children's Day"), [d(2027, 9, 20)]);
        // Alsace and Moselle: Good Friday and 26 December besides France's.
        assert_eq!(named("FR-57", 2026, "Good Friday"), [d(2026, 4, 3)]);
        assert_eq!(named("FR-6AE", 2026, "St Stephen's Day"), [d(2026, 12, 26)]);
        assert_eq!(list("FR-6AE", 2026).len(), 13);
        assert!(named("FR", 2026, "Good Friday").is_empty());
    }

    #[test]
    fn greece_moves_labour_day_out_of_easter_week_by_decision() {
        assert_eq!(named("GR", 2013, "Labour Day"), [d(2013, 5, 7)]);
        assert_eq!(named("GR", 2016, "Labour Day"), [d(2016, 5, 3)]);
        assert_eq!(named("GR", 2021, "Labour Day"), [d(2021, 5, 4)]);
        assert_eq!(named("GR", 2024, "Labour Day"), [d(2024, 5, 7)]);
        assert_eq!(named("GR", 2026, "Labour Day"), [d(2026, 5, 1)]);
        // 2005: 1 May was Easter Sunday, and the state did not move it.
        assert_eq!(named("GR", 2005, "Labour Day"), [d(2005, 5, 1)]);
        // Law 4468/2017, art. 14: a Sunday's to the Monday (2022, as
        // decided), Holy Week's to the Tuesday after Easter (Holy Saturday
        // in 2027, Easter Monday in 2000's calendar would be the same).
        assert_eq!(named("GR", 2022, "Labour Day"), [d(2022, 5, 2)]);
        assert_eq!(named("GR", 2027, "Labour Day"), [d(2027, 5, 4)]);
        assert_eq!(named("GR", 2032, "Labour Day"), [d(2032, 5, 4)]);
        assert_eq!(named("GR", 2025, "Labour Day"), [d(2025, 5, 1)]);
        assert_eq!(Day::GreekLabourDay.date(2028), Some(d(2028, 5, 1)));
    }

    #[test]
    fn japan_counts_equinoxes_substitute_and_citizens_holidays() {
        // The formula against the days the National Astronomical
        // Observatory announced.
        assert_eq!((equinox_day(2012, true), equinox_day(2012, false)), (Some(20), Some(22)));
        assert_eq!((equinox_day(2025, true), equinox_day(2025, false)), (Some(20), Some(23)));
        assert_eq!((equinox_day(2026, true), equinox_day(2026, false)), (Some(20), Some(23)));
        assert_eq!(equinox_day(2100, true), None);
        assert_eq!(
            dated("JP", 2026),
            [
                "1-1 New Year's Day",
                "1-12 Coming of Age Day",
                "2-11 National Foundation Day",
                "2-23 The Emperor's Birthday",
                "3-20 Vernal Equinox Day",
                "4-29 Showa Day",
                "5-3 Constitution Memorial Day",
                "5-4 Greenery Day",
                "5-5 Children's Day",
                "5-6 Substitute holiday",
                "7-20 Marine Day",
                "8-11 Mountain Day",
                "9-21 Respect for the Aged Day",
                "9-22 Citizens' Holiday",
                "9-23 Autumnal Equinox Day",
                "10-12 Sports Day",
                "11-3 Culture Day",
                "11-23 Labour Thanksgiving Day"
            ]
        );
        // A Sunday's substitute skips holidays from 2007 (4 May 2008, a
        // Sunday: past Children's Day to Tuesday 6th).
        assert_eq!(on("JP", d(2008, 5, 6)).as_deref(), Some("Substitute holiday"));
        // 2019: the enthronement made 30 April and 2 May citizens'
        // holidays; Children's Day on a Sunday gave 6 May.
        assert_eq!(on("JP", d(2019, 4, 30)).as_deref(), Some("Citizens' Holiday"));
        assert_eq!(on("JP", d(2019, 5, 2)).as_deref(), Some("Citizens' Holiday"));
        assert_eq!(on("JP", d(2019, 5, 6)).as_deref(), Some("Substitute holiday"));
        assert_eq!(named("JP", 2019, "The Emperor's Birthday"), Vec::<Date>::new());
        // Before 2007, 4 May was a citizens' holiday unless a Sunday.
        assert_eq!(on("JP", d(2005, 5, 4)).as_deref(), Some("Citizens' Holiday"));
        assert_eq!(on("JP", d(2003, 5, 4)), None);
        // The Olympics' years.
        assert_eq!(named("JP", 2020, "Sports Day"), [d(2020, 7, 24)]);
        assert_eq!(named("JP", 2021, "Mountain Day"), [d(2021, 8, 8)]);
        assert_eq!(on("JP", d(2021, 8, 9)).as_deref(), Some("Substitute holiday"));
        assert_eq!(named("JP", 2009, "Citizens' Holiday"), [d(2009, 9, 22)]);
    }

    #[test]
    fn canada_federal_and_provinces() {
        assert_eq!(
            dated("CA", 2026),
            [
                "1-1 New Year's Day",
                "4-3 Good Friday",
                "5-18 Victoria Day",
                "7-1 Canada Day",
                "9-7 Labour Day",
                "9-30 National Day for Truth and Reconciliation",
                "10-12 Thanksgiving",
                "11-11 Remembrance Day",
                "12-25 Christmas Day",
                "12-26 Boxing Day"
            ]
        );
        // The Monday before 25 May (2027: the 24th itself).
        assert_eq!(named("CA-ON", 2027, "Victoria Day"), [d(2027, 5, 24)]);
        assert_eq!(named("CA-QC", 2026, "National Patriotes' Day"), [d(2026, 5, 18)]);
        // A Sunday's Canada Day and Quebec's National Holiday: the Monday.
        assert_eq!(named("CA-AB", 2018, "Canada Day (substitute day)"), [d(2018, 7, 2)]);
        assert_eq!(named("CA-QC", 2018, "National Holiday (substitute day)"), [d(2018, 6, 25)]);
        assert!(named("CA", 2017, "Canada Day (substitute day)").is_empty(), "a Saturday stays");
        assert_eq!(named("CA-ON", 2026, "Family Day"), [d(2026, 2, 16)]);
        assert_eq!(named("CA-BC", 2018, "Family Day"), [d(2018, 2, 12)]);
        assert_eq!(named("CA-BC", 2019, "Family Day"), [d(2019, 2, 18)]);
        assert!(named("CA-ON", 2026, "Remembrance Day").is_empty());
        assert!(named("CA-BC", 2022, "National Day for Truth and Reconciliation").is_empty());
        assert_eq!(named("CA-BC", 2023, "National Day for Truth and Reconciliation"), [d(2023, 9, 30)]);
        assert!(named("CA-ON", 2026, "National Day for Truth and Reconciliation").is_empty());
        assert_eq!(list("CA-NS", 2014).len(), 5);
        assert_eq!(named("CA-NS", 2015, "Heritage Day"), [d(2015, 2, 16)]);
    }

    #[test]
    fn canadas_territories() {
        assert_eq!(
            dated("CA-YT", 2026),
            [
                "1-1 New Year's Day",
                "4-3 Good Friday",
                "5-18 Victoria Day",
                "6-21 National Indigenous Peoples Day",
                "7-1 Canada Day",
                "8-17 Discovery Day",
                "9-7 Labour Day",
                "9-30 National Day for Truth and Reconciliation",
                "10-12 Thanksgiving",
                "11-11 Remembrance Day",
                "12-25 Christmas Day"
            ]
        );
        assert!(named("CA-YT", 2016, "National Indigenous Peoples Day").is_empty());
        assert!(named("CA-YT", 2022, "National Day for Truth and Reconciliation").is_empty());
        assert_eq!(
            dated("CA-NU", 2026),
            [
                "1-1 New Year's Day",
                "4-3 Good Friday",
                "5-18 Victoria Day",
                "7-1 Canada Day",
                "7-9 Nunavut Day",
                "8-3 Civic Holiday",
                "9-7 Labour Day",
                "9-30 National Day for Truth and Reconciliation",
                "10-12 Thanksgiving",
                "11-11 Remembrance Day",
                "12-25 Christmas Day"
            ]
        );
        assert!(named("CA-NU", 2019, "Nunavut Day").is_empty());
        assert_eq!(named("CA-NT", 2001, "National Indigenous Peoples Day"), [d(2001, 6, 21)]);
        assert!(named("CA-NT", 2000, "National Indigenous Peoples Day").is_empty());
        assert_eq!(named("CA-NT", 2022, "National Day for Truth and Reconciliation"), [d(2022, 9, 30)]);
        assert_eq!(named("CA-NT", 2026, "Civic Holiday"), [d(2026, 8, 3)]);
        assert!(named("CA-NT", 2026, "Boxing Day").is_empty());
        assert_eq!(named("CA-NU", 2018, "Canada Day (substitute day)"), [d(2018, 7, 2)]);
    }

    #[test]
    fn australia_national_days_and_three_states() {
        assert_eq!(
            dated("AU-NSW", 2026),
            [
                "1-1 New Year's Day",
                "1-26 Australia Day",
                "4-3 Good Friday",
                "4-4 Easter Saturday",
                "4-5 Easter Sunday",
                "4-6 Easter Monday",
                "4-25 Anzac Day",
                "4-27 Anzac Day (additional day)",
                "6-8 King's Birthday",
                "10-5 Labour Day",
                "12-25 Christmas Day",
                "12-26 Boxing Day",
                "12-28 Boxing Day (substitute day)"
            ]
        );
        // Queensland: Anzac Day on a Sunday gives the Monday; Christmas on
        // a Saturday and Boxing Day on a Sunday, Monday 27th and Tuesday
        // 28th.
        assert_eq!(named("AU-QLD", 2027, "Anzac Day (substitute day)"), [d(2027, 4, 26)]);
        assert!(named("AU-QLD", 2026, "Anzac Day (substitute day)").is_empty(), "a Saturday stays");
        assert_eq!(named("AU-QLD", 2027, "Christmas Day (substitute day)"), [d(2027, 12, 27)]);
        assert_eq!(named("AU-QLD", 2027, "Boxing Day (substitute day)"), [d(2027, 12, 28)]);
        assert_eq!(named("AU-QLD", 2027, "King's Birthday"), [d(2027, 10, 4)]);
        assert_eq!(named("AU-QLD", 2022, "Queen's Birthday"), [d(2022, 10, 3)]);
        assert_eq!(named("AU-VIC", 2026, "Labour Day"), [d(2026, 3, 9)]);
        assert_eq!(named("AU-VIC", 2026, "Melbourne Cup"), [d(2026, 11, 3)]);
        // Australia Day on a Sunday: the Monday.
        assert_eq!(named("AU", 2025, "Australia Day (substitute day)"), [d(2025, 1, 27)]);
        assert_eq!(named("AU", 2022, "National Day of Mourning"), [d(2022, 9, 22)]);
        assert!(named("AU", 2026, "Easter Sunday").is_empty());
        // Before 2020: Easter Sunday in New South Wales from 2011, in
        // Victoria from 2016, in Queensland from 2017.
        assert!(named("AU-NSW", 2010, "Easter Sunday").is_empty());
        assert_eq!(named("AU-NSW", 2011, "Easter Sunday"), [d(2011, 4, 24)]);
        assert!(named("AU-VIC", 2015, "Easter Sunday").is_empty());
        assert_eq!(named("AU-VIC", 2016, "Easter Sunday"), [d(2016, 3, 27)]);
        assert!(named("AU-QLD", 2016, "Easter Sunday").is_empty());
        assert_eq!(named("AU-QLD", 2017, "Easter Sunday"), [d(2017, 4, 16)]);
        assert_eq!(named("AU-NSW", 2005, "Queen's Birthday"), [d(2005, 6, 13)]);
        // Queensland's moves: Labour Day in October from 2013 to 2015,
        // the Queen's Birthday in October in 2012 (and the Diamond
        // Jubilee in June) and from 2016.
        assert_eq!(named("AU-QLD", 2012, "Labour Day"), [d(2012, 5, 7)]);
        assert_eq!(named("AU-QLD", 2012, "Queen's Birthday"), [d(2012, 10, 1)]);
        assert_eq!(named("AU-QLD", 2012, "Queen's Diamond Jubilee"), [d(2012, 6, 11)]);
        assert_eq!(named("AU-QLD", 2014, "Labour Day"), [d(2014, 10, 6)]);
        assert_eq!(named("AU-QLD", 2014, "Queen's Birthday"), [d(2014, 6, 9)]);
        assert_eq!(named("AU-QLD", 2016, "Labour Day"), [d(2016, 5, 2)]);
        assert_eq!(named("AU-QLD", 2016, "Queen's Birthday"), [d(2016, 10, 3)]);
        assert_eq!(named("AU-QLD", 2010, "Queen's Birthday"), [d(2010, 6, 14)]);
        // Victoria's Friday before the AFL Grand Final, from 2015.
        assert_eq!(named("AU-VIC", 2015, "Friday before the AFL Grand Final"), [d(2015, 10, 2)]);
        assert_eq!(named("AU-VIC", 2020, "Friday before the AFL Grand Final"), [d(2020, 10, 23)]);
        assert_eq!(named("AU-VIC", 2026, "Friday before the AFL Grand Final"), [d(2026, 9, 25)]);
        assert!(named("AU-VIC", 2014, "Friday before the AFL Grand Final").is_empty());
        assert!(named("AU-NSW", 2026, "Friday before the AFL Grand Final").is_empty());
        // Brisbane's Royal Queensland Show day, and Queensland's days.
        assert_eq!(named("AU-QLD-BNE", 2026, "Royal Queensland Show"), [d(2026, 8, 12)]);
        assert_eq!(named("AU-QLD-BNE", 2026, "King's Birthday"), [d(2026, 10, 5)]);
        assert!(named("AU-QLD", 2026, "Royal Queensland Show").is_empty());
    }

    #[test]
    fn australias_other_states_and_territories() {
        // Western Australia 2026 as the state gives it: Labour Day on the
        // first Monday of March, Anzac Day and Boxing Day on a Saturday
        // also give the Monday, the King's Birthday as proclaimed.
        assert_eq!(
            dated("AU-WA", 2026),
            [
                "1-1 New Year's Day",
                "1-26 Australia Day",
                "3-2 Labour Day",
                "4-3 Good Friday",
                "4-5 Easter Sunday",
                "4-6 Easter Monday",
                "4-25 Anzac Day",
                "4-27 Anzac Day (substitute day)",
                "6-1 Western Australia Day",
                "9-28 King's Birthday",
                "12-25 Christmas Day",
                "12-26 Boxing Day",
                "12-28 Boxing Day (substitute day)"
            ]
        );
        // From 2028 (the Amendment Act 2026): Labour Day on the second
        // Monday of March (the third in an election year), Easter
        // Saturday, the King's Birthday in June, WA Day in November.
        assert_eq!(named("AU-WA", 2028, "Labour Day"), [d(2028, 3, 13)]);
        assert_eq!(named("AU-WA", 2029, "Labour Day"), [d(2029, 3, 19)]);
        assert_eq!(named("AU-WA", 2028, "Easter Saturday"), [d(2028, 4, 15)]);
        assert_eq!(named("AU-WA", 2028, "King's Birthday"), [d(2028, 6, 12)]);
        assert_eq!(named("AU-WA", 2028, "Western Australia Day"), [d(2028, 11, 13)]);
        assert_eq!(named("AU-WA", 2028, "New Year's Day (substitute day)"), [d(2028, 1, 3)]);
        assert_eq!(named("AU-WA", 2011, "Queen's Birthday"), [d(2011, 10, 28)]);
        assert_eq!(named("AU-WA", 2010, "Foundation Day"), [d(2010, 6, 7)]);
        assert!(named("AU-WA", 2021, "Easter Sunday").is_empty(), "from 2022");
        // The ACT: Canberra Day, Reconciliation Day (the Monday on or
        // after 27 May), the Monday declared after a Saturday's Anzac Day.
        assert_eq!(
            dated("AU-ACT", 2026),
            [
                "1-1 New Year's Day",
                "1-26 Australia Day",
                "3-9 Canberra Day",
                "4-3 Good Friday",
                "4-4 Easter Saturday",
                "4-5 Easter Sunday",
                "4-6 Easter Monday",
                "4-25 Anzac Day",
                "4-27 Anzac Day (additional day)",
                "6-1 Reconciliation Day",
                "6-8 King's Birthday",
                "10-5 Labour Day",
                "12-25 Christmas Day",
                "12-26 Boxing Day",
                "12-28 Boxing Day (substitute day)"
            ]
        );
        assert_eq!(named("AU-ACT", 2025, "Reconciliation Day"), [d(2025, 6, 2)]);
        assert_eq!(named("AU-ACT", 2020, "Reconciliation Day"), [d(2020, 6, 1)]);
        assert_eq!(named("AU-ACT", 2021, "Anzac Day (substitute day)"), [d(2021, 4, 26)]);
        assert!(named("AU-ACT", 2017, "Reconciliation Day").is_empty());
        assert_eq!(named("AU-ACT", 2007, "Canberra Day"), [d(2007, 3, 19)]);
        assert_eq!(named("AU-ACT", 2008, "Canberra Day"), [d(2008, 3, 10)]);
        // South Australia: the Public Holidays Act 2023 from 2024
        // (Easter Sunday, Proclamation Day's substitute), the Holidays Act
        // 1910 before (the Adelaide Cup in May until 2005).
        assert_eq!(
            dated("AU-SA", 2026),
            [
                "1-1 New Year's Day",
                "1-26 Australia Day",
                "3-9 Adelaide Cup Day",
                "4-3 Good Friday",
                "4-4 Easter Saturday",
                "4-5 Easter Sunday",
                "4-6 Easter Monday",
                "4-25 Anzac Day",
                "6-8 King's Birthday",
                "10-5 Labour Day",
                "12-25 Christmas Day",
                "12-26 Proclamation Day",
                "12-28 Proclamation Day (substitute day)"
            ]
        );
        assert!(named("AU-SA", 2023, "Easter Sunday").is_empty());
        assert_eq!(named("AU-SA", 2005, "Adelaide Cup Day"), [d(2005, 5, 16)]);
        assert_eq!(named("AU-SA", 2006, "Adelaide Cup Day"), [d(2006, 3, 13)]);
        assert_eq!(named("AU-SA", 2021, "Anzac Day (substitute day)"), [d(2021, 4, 26)]);
        assert!(named("AU-SA", 2027, "Anzac Day (substitute day)").is_empty(), "the 2023 Act moves nothing");
        // Tasmania: Eight Hours Day, no Easter Saturday, Easter Tuesday
        // until 2010, Easter Sunday from 2027.
        assert_eq!(
            dated("AU-TAS", 2026),
            [
                "1-1 New Year's Day",
                "1-26 Australia Day",
                "3-9 Eight Hours Day",
                "4-3 Good Friday",
                "4-6 Easter Monday",
                "4-25 Anzac Day",
                "6-8 King's Birthday",
                "12-25 Christmas Day",
                "12-26 Boxing Day",
                "12-28 Boxing Day (substitute day)"
            ]
        );
        assert_eq!(named("AU-TAS", 2005, "Easter Tuesday"), [d(2005, 3, 29)]);
        assert!(named("AU-TAS", 2011, "Easter Tuesday").is_empty());
        assert_eq!(named("AU-TAS", 2027, "Easter Sunday"), [d(2027, 3, 28)]);
        // The Northern Territory: May Day, Picnic Day, Easter Sunday from
        // 2024.
        assert_eq!(
            dated("AU-NT", 2026),
            [
                "1-1 New Year's Day",
                "1-26 Australia Day",
                "4-3 Good Friday",
                "4-4 Easter Saturday",
                "4-5 Easter Sunday",
                "4-6 Easter Monday",
                "4-25 Anzac Day",
                "5-4 May Day",
                "6-8 King's Birthday",
                "8-3 Picnic Day",
                "12-25 Christmas Day",
                "12-26 Boxing Day",
                "12-28 Boxing Day (substitute day)"
            ]
        );
        assert!(named("AU-NT", 2023, "Easter Sunday").is_empty());
        assert_eq!(named("AU-NT", 2027, "Anzac Day (substitute day)"), [d(2027, 4, 26)]);
    }

    #[test]
    fn ireland_italy_netherlands_austria_and_spain() {
        // St Brigid's Day: the first Monday of February, or 1 February on
        // a Friday.
        assert_eq!(named("IE", 2023, "St Brigid's Day"), [d(2023, 2, 6)]);
        assert_eq!(named("IE", 2026, "St Brigid's Day"), [d(2026, 2, 2)]);
        assert_eq!(named("IE", 2030, "St Brigid's Day"), [d(2030, 2, 1)]);
        assert!(named("IE", 2022, "St Brigid's Day").is_empty());
        assert_eq!(named("IE", 2022, "Day of Remembrance and Recognition"), [d(2022, 3, 18)]);
        assert_eq!(named("IE", 2026, "October Bank Holiday"), [d(2026, 10, 26)]);
        assert!(!list("IE", 2027).iter().any(|h| h.2.contains('(')), "nothing moves");
        // Italy: 13 days from 2026 (St Francis), Republic Day's Sunday in 2000.
        assert_eq!(list("IT", 2026).len(), 13);
        assert!(named("IT", 2025, "St Francis of Assisi").is_empty());
        assert_eq!(named("IT", 2000, "Republic Day"), [d(2000, 6, 4)]);
        assert_eq!(named("IT", 2011, "150th anniversary of the Unification of Italy"), [d(2011, 3, 17)]);
        // The Netherlands: King's Day on a Sunday the Saturday before.
        assert_eq!(named("NL", 2014, "King's Day"), [d(2014, 4, 26)]);
        assert_eq!(named("NL", 2026, "King's Day"), [d(2026, 4, 27)]);
        assert_eq!(named("NL", 2006, "Queen's Day"), [d(2006, 4, 29)]);
        assert!(named("NL", 2014, "Queen's Day").is_empty());
        assert_eq!(list("AT", 2026).len(), 13);
        assert_eq!(named("AT", 2026, "Corpus Christi"), [d(2026, 6, 4)]);
        assert_eq!(
            dated("ES", 2026),
            [
                "1-1 New Year's Day",
                "4-3 Good Friday",
                "5-1 Labour Day",
                "8-15 Assumption Day",
                "10-12 National Day of Spain",
                "11-1 All Saints' Day",
                "12-6 Constitution Day",
                "12-8 Immaculate Conception",
                "12-25 Christmas Day"
            ]
        );
    }

    #[test]
    fn swiss_cantons_keep_their_own_days() {
        assert_eq!(
            dated("CH-ZH", 2026),
            ["1-1 New Year's Day", "4-3 Good Friday", "4-6 Easter Monday", "5-1 Labour Day", "5-14 Ascension Day", "5-25 Whit Monday", "8-1 Swiss National Day", "12-25 Christmas Day", "12-26 St Stephen's Day"]
        );
        // Geneva's Fast: the Thursday after the first Sunday of September;
        // Vaud's: the Monday after the third.
        assert_eq!(named("CH-GE", 2026, "Geneva Fast"), [d(2026, 9, 10)]);
        assert_eq!(named("CH-GE", 2026, "Restoration of the Republic"), [d(2026, 12, 31)]);
        assert_eq!(named("CH-VD", 2026, "Federal Fast Monday"), [d(2026, 9, 21)]);
        assert_eq!(named("CH-BE", 2026, "Berchtold's Day"), [d(2026, 1, 2)]);
        assert!(named("CH-TI", 2026, "Good Friday").is_empty());
        assert_eq!(named("CH-TI", 2026, "St Peter and St Paul"), [d(2026, 6, 29)]);
        assert!(named("CH-GE", 2026, "St Stephen's Day").is_empty());
    }

    #[test]
    fn the_other_swiss_cantons() {
        // Aargau: the days of every district.
        assert_eq!(dated("CH-AG", 2026), ["1-1 New Year's Day", "4-3 Good Friday", "5-14 Ascension Day", "8-1 Swiss National Day", "12-25 Christmas Day"]);
        // Fribourg's Catholic and Reformed communes.
        assert_eq!(
            dated("CH-FR-CATH", 2026),
            [
                "1-1 New Year's Day",
                "4-3 Good Friday",
                "5-14 Ascension Day",
                "6-4 Corpus Christi",
                "8-1 Swiss National Day",
                "8-15 Assumption Day",
                "11-1 All Saints' Day",
                "12-8 Immaculate Conception",
                "12-25 Christmas Day"
            ]
        );
        assert_eq!(
            dated("CH-FR-REF", 2026),
            [
                "1-1 New Year's Day",
                "1-2 Berchtold's Day",
                "4-3 Good Friday",
                "4-6 Easter Monday",
                "5-14 Ascension Day",
                "5-25 Whit Monday",
                "8-1 Swiss National Day",
                "12-25 Christmas Day",
                "12-26 St Stephen's Day"
            ]
        );
        assert_eq!(list("CH-FR", 2026).len(), 5);
        // Lucerne, Valais, Schwyz: the Catholic days; Valais keeps no Good
        // Friday, Schwyz no St Stephen's Day.
        assert_eq!(
            dated("CH-LU", 2026),
            [
                "1-1 New Year's Day",
                "4-3 Good Friday",
                "5-14 Ascension Day",
                "6-4 Corpus Christi",
                "8-1 Swiss National Day",
                "8-15 Assumption Day",
                "11-1 All Saints' Day",
                "12-25 Christmas Day",
                "12-26 St Stephen's Day"
            ]
        );
        assert!(named("CH-VS", 2026, "Good Friday").is_empty());
        assert_eq!(named("CH-VS", 2026, "St Joseph's Day"), [d(2026, 3, 19)]);
        assert_eq!(named("CH-SZ", 2026, "St Joseph's Day"), [d(2026, 3, 19)]);
        assert!(named("CH-SZ", 2026, "St Stephen's Day").is_empty());
        assert_eq!(named("CH-ZG", 2026, "Immaculate Conception"), [d(2026, 12, 8)]);
        assert_eq!(named("CH-JU", 2026, "Labour Day"), [d(2026, 5, 1)]);
        assert!(named("CH-SO", 2026, "Labour Day").is_empty(), "an afternoon only");
        assert_eq!(named("CH-SO", 2026, "Assumption Day"), [d(2026, 8, 15)]);
        assert_eq!(named("CH-TG", 2026, "Berchtold's Day"), [d(2026, 1, 2)]);
        assert!(named("CH-GL", 2026, "Whit Monday").is_empty());
        // The Näfelser Fahrt: the first Thursday of April, a week later
        // when that is Holy Thursday (2026).
        assert_eq!(named("CH-GL", 2026, "N\u{e4}felser Fahrt"), [d(2026, 4, 9)]);
        assert_eq!(named("CH-GL", 2027, "N\u{e4}felser Fahrt"), [d(2027, 4, 1)]);
        assert_eq!(named("CH-GL", 2028, "N\u{e4}felser Fahrt"), [d(2028, 4, 6)]);
        // Neuchâtel: 1 March; 2 January and 26 December only on a Monday.
        assert_eq!(named("CH-NE", 2026, "Republic Day"), [d(2026, 3, 1)]);
        assert!(named("CH-NE", 2026, "Berchtold's Day").is_empty());
        assert_eq!(named("CH-NE", 2023, "Berchtold's Day"), [d(2023, 1, 2)]);
        assert_eq!(named("CH-NE", 2022, "St Stephen's Day"), [d(2022, 12, 26)]);
        assert!(named("CH-NE", 2026, "St Stephen's Day").is_empty());
        // Appenzell: no St Stephen's Day after a Christmas on a Monday
        // (2028), nor in Ausserrhoden after one on a Friday (2026).
        assert!(named("CH-AI", 2028, "St Stephen's Day").is_empty());
        assert_eq!(named("CH-AI", 2026, "St Stephen's Day"), [d(2026, 12, 26)]);
        assert!(named("CH-AR", 2026, "St Stephen's Day").is_empty());
        assert_eq!(named("CH-AR", 2027, "St Stephen's Day"), [d(2027, 12, 26)]);
        assert!(named("CH-AR", 2028, "St Stephen's Day").is_empty());
    }

    #[test]
    fn spains_communities_by_each_years_resolution() {
        // 2026 (BOE-A-2025-21667): Madrid, Catalonia, Andalusia, the
        // Basque Country, Ceuta.
        let madrid: Vec<String> = dated("ES-MD", 2026);
        assert_eq!(
            madrid,
            [
                "1-1 New Year's Day",
                "1-6 Epiphany",
                "4-2 Holy Thursday",
                "4-3 Good Friday",
                "5-1 Labour Day",
                "5-2 Community of Madrid Day",
                "8-15 Assumption Day",
                "10-12 National Day of Spain",
                "11-1 All Saints' Day",
                "11-2 All Saints' Day (substitute day)",
                "12-6 Constitution Day",
                "12-7 Constitution Day (substitute day)",
                "12-8 Immaculate Conception",
                "12-25 Christmas Day"
            ]
        );
        assert_eq!(named("ES-CT", 2026, "Easter Monday"), [d(2026, 4, 6)]);
        assert_eq!(named("ES-CT", 2026, "St John's Day"), [d(2026, 6, 24)]);
        assert_eq!(named("ES-CT", 2026, "National Day of Catalonia"), [d(2026, 9, 11)]);
        assert_eq!(named("ES-CT", 2026, "St Stephen's Day"), [d(2026, 12, 26)]);
        assert!(named("ES-CT", 2026, "Holy Thursday").is_empty());
        assert_eq!(named("ES-AN", 2026, "Andalusia Day"), [d(2026, 2, 28)]);
        assert_eq!(named("ES-PV", 2026, "St James' Day"), [d(2026, 7, 25)]);
        assert_eq!(named("ES-PV", 2026, "St Joseph's Day"), [d(2026, 3, 19)]);
        assert_eq!(named("ES-CE", 2026, "Eid al-Adha"), [d(2026, 5, 27)]);
        // 2027: Andalusia Day (a Sunday) on Monday 1 March; 2022:
        // Christmas on a Sunday, the Monday after.
        assert_eq!(named("ES-AN", 2027, "Andalusia Day"), [d(2027, 3, 1)]);
        assert_eq!(named("ES-MD", 2022, "Christmas Day (substitute day)"), [d(2022, 12, 26)]);
        assert_eq!(named("ES-GA", 2019, "Galician Literature Day"), [d(2019, 5, 17)]);
        // Before the years written here, only the national days.
        assert_eq!(list("ES-MD", 2018), list("ES", 2018));
        assert!(named("ES", 2026, "Epiphany").is_empty());
    }

    #[test]
    fn regions_their_defaults_and_a_day_by_date() {
        assert_eq!(on("DE-BY", d(2026, 12, 25)).as_deref(), Some("Christmas Day"));
        assert_eq!(on("gb-eaw", d(2026, 12, 28)).as_deref(), Some("Boxing Day (substitute day)"));
        assert_eq!(on("PL", d(2026, 12, 23)), None);
        assert_eq!(on("Atlantis", d(2026, 12, 25)), None);
        assert!(holidays("US", 1999).is_empty(), "the rules are written from 2000");
        assert_eq!(region_of_country("GB"), Some("GB-EAW"));
        assert_eq!(region_of_country("pl"), Some("PL"));
        assert_eq!(region_of_country("DE"), Some("DE"));
        assert_eq!(region_of_country("JP"), Some("JP"));
        assert_eq!(region_of_country("ch"), Some("CH-ZH"));
        assert_eq!(region_of_country("BR"), None);
        // Every region has rules, every year from its country's first: at
        // least five days (Nova Scotia's labour code has five before
        // 2015), and each code once.
        for (i, r) in REGIONS.iter().enumerate() {
            assert!(region(r.code).is_some());
            assert!(!REGIONS[..i].iter().any(|o| o.code.eq_ignore_ascii_case(r.code)), "{}", r.code);
            let country = COUNTRIES.iter().find(|c| r.code.split('-').next() == Some(c.code)).unwrap();
            assert!(holidays(r.code, country.first - 1).is_empty(), "{}", r.code);
            for year in country.first..2040 {
                let days = holidays(r.code, year);
                assert!(days.len() >= 5, "{} {year}", r.code);
                assert!(days.iter().all(|h| h.date.year == year), "{} {year}", r.code);
            }
        }
    }
}
