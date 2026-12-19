# Public holidays

The clock's calendar can mark public holidays (Settings, Date and time,
Calendar and clocks: "Show public holidays", off by default). A holiday's
day has a bar under its number and the weekend's colour; its name follows
the date in the chosen day's line and in what a screen reader says
("Friday, 25 December 2026, Christmas Day").

The rules are `crates/otw-win32-core/src/win32/clock/holidays.rs`, worked
out for each year from 2000 on. They are OTW's own, written as code from
each country's law (public facts); no holiday data set is copied, and
nothing is taken from Windows or Microsoft.

## Regions and sources

| Region | Codes | Source of the rules |
|---|---|---|
| Australia | `AU` (the days every state keeps), `AU-ACT`, `AU-NSW`, `AU-NT`, `AU-QLD`, `AU-QLD-BNE` (Brisbane), `AU-SA`, `AU-TAS`, `AU-VIC`, `AU-WA` | New South Wales' Public Holidays Act 2010 (Easter Sunday from 2011; the orders for the Monday after Anzac Day in 2026 and 2027); Queensland's Holidays Act 1983 (as amended in 2012: Labour Day on the first Monday of October from 2013 to 2015, the Queen's Birthday on 1 October 2012 with the Diamond Jubilee on 11 June 2012; and in 2015: Labour Day back in May and the Sovereign's Birthday in October from 2016; Easter Sunday from 2017) and its yearly appointment of the Royal Queensland Show day in Brisbane; Victoria's Public Holidays Act 1993 (Easter Sunday from 2016, the Friday before the AFL Grand Final from 2015, fixed each year); South Australia's Holidays Act 1910 (with the proclamations that moved the Adelaide Cup from the third Monday of May to the second Monday of March from 2006) and Public Holidays Act 2023 (from 2024: Easter Sunday, the Adelaide Cup in the Act, no Monday after a Sunday's Anzac Day); Western Australia's Public and Bank Holidays Act 1972 (Foundation Day renamed Western Australia Day in 2012, Easter Sunday from 2022, and from 2028 the Public and Bank Holiday Amendment Act 2026: Labour Day on the second Monday of March, the third in a state election year, Easter Saturday, the King's Birthday in June, Western Australia Day in November); Tasmania's Statutory Holidays Act 2000 (Easter Tuesday a general holiday until 2010, Easter Sunday from 2027 by Act No. 18 of 2026); the ACT's Holidays Act 1958 (Canberra Day on the second Monday of March from 2008, the third before; Easter Sunday from 2016; Reconciliation Day, the Monday on or after 27 May, from 2018; the Mondays declared after Anzac Day on a Saturday in 2020 and 2026); the Northern Territory's Public Holidays Act 1981 (Easter Sunday from 2024); the National Day of Mourning of 22 September 2022 |
| Austria | `AT` | Feiertagsruhegesetz 1957, section 1 |
| Canada | `CA` (federal), `CA-AB`, `CA-BC`, `CA-MB`, `CA-NB`, `CA-NL`, `CA-NS`, `CA-NT`, `CA-NU`, `CA-ON`, `CA-PE`, `CA-QC`, `CA-SK`, `CA-YT` | Canada Labour Code, section 166 (general holidays; the National Day for Truth and Reconciliation from 2021) for `CA`; each province's employment standards law for its own: Alberta's Employment Standards Code, British Columbia's Employment Standards Act (Family Day from 2013, on the third Monday from 2019; 30 September from 2023), Manitoba's Employment Standards Code (Louis Riel Day from 2008; 30 September from 2024), New Brunswick's Employment Standards Act (Family Day from 2018), Newfoundland and Labrador's Labour Standards Act, Nova Scotia's Labour Standards Code (Heritage Day from 2015), Ontario's Employment Standards Act, 2000 (Family Day from 2008), Prince Edward Island's Employment Standards Act (Islander Day from 2009; 30 September from 2022), Quebec's Act respecting labour standards and National Holiday Act (National Patriotes' Day from 2003), The Saskatchewan Employment Act (Family Day from 2007); for the territories, Yukon's Employment Standards Act (National Indigenous Peoples Day from 2017, by the amendment of May 2017; 30 September from 2023, by the National Day for Truth and Reconciliation Act of 2022), the Northwest Territories' Employment Standards Act (21 June from 2001; 30 September from 2022, Bill 47) and Nunavut's Labour Standards Act (Nunavut Day from 2020, S.Nu. 2019, c. 21; 30 September from 2022, S.Nu. 2022, c. 7); the Holidays Act for Canada Day on a Sunday |
| France | `FR`, `FR-6AE` (Alsace), `FR-57` (Moselle) | Code du travail, article L3133-1; in Alsace and Moselle also article L3134-13 (Good Friday, 26 December) |
| Germany | `DE` (national days), `DE-BW` ... `DE-TH` (the 16 states); parts of states: `DE-BY-AUG` (Augsburg), `DE-BY-CATH` (Bavaria's mostly Catholic communities), `DE-SN-CC` and `DE-TH-CC` (the communities of Saxony and Thuringia that keep Corpus Christi) | Einigungsvertrag (German Unity Day) and each state's Feiertagsgesetz; Reformation Day in Bremen, Hamburg, Lower Saxony and Schleswig-Holstein from 2018, everywhere in 2017; International Women's Day in Berlin from 2019 and Mecklenburg-Vorpommern from 2023; World Children's Day in Thuringia from 2019; Berlin's Day of Liberation in 2020 and 2025; Bavaria's FTG article 1 (Assumption Day in communities with a mostly Catholic population, Augsburg's Peace Festival on 8 August), Saxony's SächsSFG section 1 and its ordinance, Thuringia's ThürFtG section 2 (Corpus Christi) |
| Greece | `GR` | Law 1157/1981 and the public sector's days off; Labour Day moved out of Easter week by the Minister of Labour's decision in 2013 (9280/196, FEK B 774: 7 May) and 2016 (12618/288, FEK B 826: 3 May), and from 2017 under Law 4468/2017, article 14, which lets the Minister move 1 May to another working day when it falls on a Sunday, in Holy Week or on Easter Monday: the decisions moved a Sunday's to the Monday (2 May 2022) and a Holy Week's to the Tuesday after Easter (4 May 2021, 7 May 2024), and OTW takes that as the rule for later years. In 2005 (1 May was Easter Sunday) the state declined to move it |
| Ireland | `IE` | Organisation of Working Time Act 1997, Schedule 2, as amended (St Brigid's Day from 2023; 18 March 2022) |
| Italy | `IT` | Legge 260/1949 as amended by Legge 54/1977 and DPR 792/1985; Legge 336/2000 (2 June from 2001, before it the first Sunday of June); Legge 151/2025 (4 October from 2026); the law of 2011 for 17 March 2011 |
| Japan | `JP` | Act on National Holidays (Law 178 of 1948) as amended: the Happy Monday laws (Coming of Age Day and Sports Day from 2000, Marine Day and Respect for the Aged Day from 2003), Showa Day and Greenery Day from 2007, Mountain Day from 2016, the Emperor's Birthday of each reign, the special laws for 2019 and for the Olympics' days of 2020 and 2021; the substitute holiday (article 3(2)) and the citizens' holiday (article 3(3)) |
| Netherlands | `NL` | Algemene termijnenwet, article 3 (King's Day from 2014, Queen's Day before; on a Sunday the Saturday before) |
| Poland | `PL` | Ustawa z dnia 18 stycznia 1951 r. o dniach wolnych od pracy, as amended (Epiphany from 2011, Christmas Eve from 2025); the act of 2018 for 12 November 2018 |
| Spain | `ES` (national days), `ES-AN`, `ES-AR`, `ES-AS`, `ES-CB`, `ES-CE`, `ES-CL`, `ES-CM`, `ES-CN`, `ES-CT`, `ES-EX`, `ES-GA`, `ES-IB`, `ES-MC`, `ES-MD`, `ES-ML`, `ES-NC`, `ES-PV`, `ES-RI`, `ES-VC` (the 17 communities, Ceuta and Melilla) | Real Decreto 2001/1983, article 45, and the Estatuto de los Trabajadores, article 37.2: the days no community may replace. A community's days are set every year by its own decree (article 45.3: which of Epiphany, Holy Thursday, Easter Monday, St Joseph or St James to keep, whether to keep the Monday after a national day on a Sunday, and its own days); the Dirección General de Trabajo publishes the year's list for every community in the BOE, and OTW writes each year's days from that resolution: 2019 (BOE-A-2018-14369), 2020 (BOE-A-2019-14552), 2021 (BOE-A-2020-13343), 2022 (BOE-A-2021-17113), 2023 (BOE-A-2022-16755), 2024 (BOE-A-2023-22014), 2025 (BOE-A-2024-21316), 2026 (BOE-A-2025-21667), 2027 (BOE-A-2026-21254) |
| Switzerland | all 26 cantons: `CH-AG`, `CH-AI`, `CH-AR`, `CH-BE`, `CH-BL`, `CH-BS`, `CH-FR` (with `CH-FR-CATH` and `CH-FR-REF`, its Catholic and Reformed communes), `CH-GE`, `CH-GL`, `CH-GR`, `CH-JU`, `CH-LU`, `CH-NE`, `CH-NW`, `CH-OW`, `CH-SG`, `CH-SH`, `CH-SO`, `CH-SZ`, `CH-TG`, `CH-TI`, `CH-UR`, `CH-VD`, `CH-VS`, `CH-ZG`, `CH-ZH` | The Federal Constitution, article 110 (1 August), and each canton's law on public holidays: Zurich's Ruhetags- und Ladenöffnungsgesetz, Bern's Gesetz über die Ruhetage, Basel-Stadt's Ruhetagsgesetz, Geneva's Loi sur les jours fériés, Vaud's and Ticino's lists of official holidays; for the other twenty, the days each canton's law makes equal to a Sunday under the Arbeitsgesetz, article 20a (at most eight besides 1 August), as the State Secretariat for Economic Affairs' directory of the cantons' days gives them (as of 12 December 2024), with its notes on parts of cantons: Aargau's districts, Appenzell's St Stephen's Day (Innerrhoden: not when it would make three days of rest in a row; Ausserrhoden: not after a Christmas on a Monday or a Friday), Fribourg's Catholic and Reformed communes, Neuchâtel's 2 January and 26 December (only on a Monday), Solothurn's Bucheggberg district; Glarus' Näfelser Fahrt (the first Thursday of April, the Thursday after Easter when that is Holy Thursday) |
| United Kingdom | `GB-EAW` (England and Wales), `GB-SCT`, `GB-NIR` | Banking and Financial Dealings Act 1971, St Andrew's Day Bank Holiday (Scotland) Act 2007, and the royal proclamations that moved or added days (2002, 2011, 2012, 2020, 2022, 2023) |
| United States | `US` (federal) | 5 U.S.C. 6103 (Juneteenth from 2021) and Executive Order 11582 (a Saturday's holiday kept on the Friday before, a Sunday's on the Monday) |

Codes are ISO 3166 (and BS 6879's `GB-EAW`); a part of a German state
(or of Queensland or Fribourg) has OTW's own code, its state's and a
suffix (`DE-BY-AUG`, `AU-QLD-BNE`, `CH-FR-CATH`), and keeps its state's
days and its own.

## The rules

A rule is one of: a fixed date; the nth (or last) weekday of a month,
or days after it (Geneva's Fast, the Thursday after the first Sunday of
September); a day counted from Easter, Western (the Gregorian computus)
or Orthodox (the Julian computus, moved to the Gregorian calendar); the
last weekday before a date (Saxony's Day of Repentance and Prayer, the
Wednesday before 23 November; Canada's Victoria Day, the Monday before
25 May), or the first on or after one (the ACT's Reconciliation Day, the
Monday on or after 27 May); a date only on a given weekday, or unless
the day before is one (Neuchâtel's and Appenzell's 2 January and St
Stephen's Day); Greece's Labour Day and Glarus' Näfelser Fahrt, each
its own rule; a date unless it is a Sunday, then the Saturday before (the
Netherlands' King's Day); a date if it is a Friday, else the month's
first Monday (Ireland's St Brigid's Day); Japan's equinox days, from the
formula int(20.8431 + 0.242194 (y - 1980) - int((y - 1980) / 4)) for
March and the same with 23.2488 for September (valid 1980 to 2099); or a
day of one year. A rule can hold from a year
on, skip years (the UK's Spring bank holiday in jubilee years), and hold
in some regions of its country only.

On a weekend, a US federal holiday is also kept on the Friday before or
the Monday after ("Independence Day (observed)"), and a UK bank holiday
that the law moves gets a substitute day on the next weekday that is not
already a holiday ("Boxing Day (substitute day)"); Australia's states do
the same for New Year's Day, Australia Day, Christmas and Boxing Day
(South Australia's Proclamation Day), and Western Australia for Anzac
Day. Where a state's law keeps the Monday instead of the weekend day
(Australia Day; New Year's Day in Tasmania), OTW shows both.
Canada Day (and Quebec's National Holiday, and Anzac Day in Queensland,
the ACT, the Northern Territory and, until 2023, South Australia) on a
Sunday is also kept on the Monday. In Japan a holiday on a Sunday
gives a substitute holiday on the next day that is not a holiday (from
2007; before, the Monday), and a day between two holidays is a
citizens' holiday (before 2007 not on a Sunday). Ireland moves nothing:
its Act gives an employee another benefit instead. The other countries
move nothing.

## Which region

The user's choice, kept under their key in `Software\OTW\Clock`
(`Holidays`, `HolidayRegion`). Until they choose, the country of their
time zone's main city (CLDR's territory for the IANA zone, see
docs/time-zones.md): Pacific Standard Time gives the US, Central European
Standard Time Poland, GMT Standard Time England and Wales. The user's own
region setting (#22) will take that place once there is one.

## Known limits

- Countries other than those above have no rules yet.
- Australia: days a state appoints each year are given for the years
  published: Victoria's Friday before the AFL Grand Final for 2015 to
  2026 (2027's waits on the AFL's fixture), Brisbane's Royal Queensland
  Show day for 2023 to 2027, Western Australia's Sovereign's Birthday for
  2011 and 2021 to 2027 (from 2028 the Act fixes it; the other years'
  proclamations are not written here, so before 2021 it is missing but
  for 2011). Western Australia's Show Day from 2028 (by proclamation, not
  yet appointed), the ACT's Family and Community Day (2007 to 2017, set
  from the school terms), part-day holidays (Christmas Eve and New
  Year's Eve evenings in South Australia, the Northern Territory and
  Queensland), local days (Tasmania's Royal Hobart Regatta and
  Recreation Day, show days outside Brisbane, Western Australia's regional
  King's Birthday dates) and New South Wales' Bank Holiday (banks only)
  are left out.
- Canada: Quebec's Good Friday stands for "Good Friday or Easter
  Monday", the employer's choice.
- Spain: the communities' days are written for 2019 to 2027, the years
  of the resolutions above; before 2019 and after 2027 a community shows
  the national days that cannot be replaced only (Epiphany, Holy
  Thursday, Easter Monday, 19 March and 25 July are a community's
  choice). Days of a part of a community (an island of the Canaries,
  Aran in Catalonia) and the two local days of each municipality are not
  there.
- Switzerland: the cantons OTW does not split shows the days kept in
  all of it (Aargau: New Year's Day, Good Friday, Ascension, Christmas;
  each district adds its own) or its main part (Solothurn outside the
  Bucheggberg district, which keeps no Corpus Christi, Assumption or All
  Saints' Day; Neuchâtel outside Le Landeron, which adds Corpus Christi).
  Half days (Solothurn's Labour Day afternoon) and local days (Zurich's
  Sechseläuten and Knabenschiessen afternoons) are left out.
- Parts of German states and Alsace-Moselle are regions of their own:
  OTW does not know which community the user is in. In Alsace and
  Moselle Good Friday is by the law a holiday only in communes with a
  Protestant or mixed church; it is shown for the whole region.
- Greece: a later decision that moves Labour Day otherwise than the
  rule above comes with an update of OTW.
- One-off days decided later (a state funeral, a jubilee) come with an
  update of OTW.
