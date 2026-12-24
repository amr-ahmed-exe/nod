use super::job_sources::fold;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const AREAS: &[(&[&str], &str)] = &[
    (
        &["Middle East", "MENA", "EMEA"],
        "AE BH CY EG IL IQ IR JO KW LB OM PS QA SA SY TR YE",
    ),
    (&["GCC", "Gulf"], "AE BH KW OM QA SA"),
    (&["North Africa", "MENA"], "DZ EG LY MA SD TN"),
    (
        &["Africa", "EMEA"],
        "AO BF BI BJ BW CD CF CG CI CM CV DJ DZ EG ER ET GA GH GM GN GQ GW KE KM LR LS LY MA MG ML MR MU MW MZ NA NE NG RW SC SD SL SN SO SS ST SZ TD TG TN TZ UG ZA ZM ZW",
    ),
    (
        &["Europe", "EMEA"],
        "AD AL AM AT AZ BA BE BG BY CH CY CZ DE DK EE ES FI FR GB GE GR HR HU IE IS IT LI LT LU LV MC MD ME MK MT NL NO PL PT RO RS SE SI SK SM TR UA XK",
    ),
    (
        &["European Union", "EU"],
        "AT BE BG CY CZ DE DK EE ES FI FR GR HR HU IE IT LT LU LV MT NL PL PT RO SE SI SK",
    ),
    (
        &["Asia", "APAC", "Asia-Pacific", "Asia Pacific"],
        "AF BD BN BT CN HK ID IN JP KG KH KR KZ LA LK MM MN MO MV MY NP PH PK SG TH TJ TL TM TW UZ VN",
    ),
    (
        &["APAC", "Asia-Pacific", "Asia Pacific", "Oceania"],
        "AU FJ NZ PG",
    ),
    (
        &["Latin America", "LATAM", "Americas"],
        "AR BO BR CL CO CR CU DO EC GT HN MX NI PA PE PR PY SV UY VE",
    ),
    (&["Caribbean", "Americas"], "BB BS CU DO HT JM PR TT"),
    (&["North America", "Americas"], "CA MX US"),
];

const ALIASES: &[(&str, &str)] = &[
    ("uae", "AE"),
    ("uk", "GB"),
    ("britain", "GB"),
    ("england", "GB"),
    ("us", "US"),
    ("usa", "US"),
    ("u.s.", "US"),
    ("america", "US"),
    ("turkey", "TR"),
    ("czech republic", "CZ"),
    ("ivory coast", "CI"),
    ("korea", "KR"),
];

const COUNTRIES: &[(&str, &str, &[&str])] = &[
    ("AD", "Andorra", &["Andorra"]),
    (
        "AE",
        "United Arab Emirates",
        &["Abu Dhabi", "Dubai", "Sharjah"],
    ),
    ("AF", "Afghanistan", &["Kabul"]),
    ("AL", "Albania", &["Tirane"]),
    ("AM", "Armenia", &["Yerevan"]),
    ("AO", "Angola", &["Luanda"]),
    (
        "AR",
        "Argentina",
        &["Buenos Aires", "Catamarca", "Cordoba", "Jujuy", "Mendoza"],
    ),
    ("AT", "Austria", &["Vienna"]),
    (
        "AU",
        "Australia",
        &[
            "Macquarie",
            "Adelaide",
            "Brisbane",
            "Broken Hill",
            "Darwin",
            "Eucla",
            "Hobart",
            "Lindeman",
            "Lord Howe",
            "Melbourne",
            "Perth",
            "Sydney",
        ],
    ),
    ("AZ", "Azerbaijan", &["Baku"]),
    ("BA", "Bosnia & Herzegovina", &["Sarajevo"]),
    ("BB", "Barbados", &["Barbados"]),
    ("BD", "Bangladesh", &["Dhaka"]),
    ("BE", "Belgium", &["Brussels"]),
    ("BF", "Burkina Faso", &["Ouagadougou"]),
    ("BG", "Bulgaria", &["Sofia"]),
    ("BH", "Bahrain", &["Bahrain", "Manama"]),
    ("BI", "Burundi", &["Bujumbura"]),
    ("BJ", "Benin", &["Porto-Novo"]),
    ("BN", "Brunei", &["Brunei"]),
    ("BO", "Bolivia", &["La Paz"]),
    (
        "BR",
        "Brazil",
        &[
            "Araguaina",
            "Bahia",
            "Belem",
            "Boa Vista",
            "Campo Grande",
            "Cuiaba",
            "Eirunepe",
            "Fortaleza",
            "Maceio",
            "Manaus",
            "Noronha",
            "Porto Velho",
            "Recife",
            "Rio Branco",
            "Santarem",
            "Sao Paulo",
        ],
    ),
    ("BS", "Bahamas", &["Nassau"]),
    ("BT", "Bhutan", &["Thimphu"]),
    ("BW", "Botswana", &["Gaborone"]),
    ("BY", "Belarus", &["Minsk"]),
    (
        "CA",
        "Canada",
        &[
            "Blanc-Sablon",
            "Cambridge Bay",
            "Coral Harbour",
            "Creston",
            "Dawson",
            "Dawson Creek",
            "Edmonton",
            "Fort Nelson",
            "Glace Bay",
            "Goose Bay",
            "Halifax",
            "Inuvik",
            "Iqaluit",
            "Moncton",
            "Rankin Inlet",
            "Regina",
            "Resolute",
            "St Johns",
            "Swift Current",
            "Toronto",
            "Vancouver",
            "Whitehorse",
            "Winnipeg",
        ],
    ),
    ("CD", "Congo - Kinshasa", &["Kinshasa", "Lubumbashi"]),
    ("CF", "Central African Republic", &["Bangui"]),
    ("CG", "Congo - Brazzaville", &["Brazzaville"]),
    ("CH", "Switzerland", &["Zurich"]),
    ("CI", "Côte d’Ivoire", &["Abidjan"]),
    (
        "CL",
        "Chile",
        &["Coyhaique", "Punta Arenas", "Santiago", "Easter"],
    ),
    ("CM", "Cameroon", &["Douala"]),
    ("CN", "China", &["Shanghai", "Urumqi"]),
    ("CO", "Colombia", &["Bogota"]),
    ("CR", "Costa Rica", &["Costa Rica"]),
    ("CU", "Cuba", &["Havana"]),
    ("CV", "Cape Verde", &["Cape Verde"]),
    ("CY", "Cyprus", &["Famagusta", "Nicosia"]),
    ("CZ", "Czechia", &["Prague"]),
    ("DE", "Germany", &["Berlin", "Busingen"]),
    ("DJ", "Djibouti", &["Djibouti"]),
    ("DK", "Denmark", &["Copenhagen"]),
    ("DO", "Dominican Republic", &["Santo Domingo"]),
    ("DZ", "Algeria", &["Algiers"]),
    ("EC", "Ecuador", &["Guayaquil", "Galapagos"]),
    ("EE", "Estonia", &["Tallinn"]),
    (
        "EG",
        "Egypt",
        &[
            "Cairo",
            "New Cairo",
            "Giza",
            "6th of October",
            "6 October",
            "Alexandria",
            "Mansoura",
            "Tanta",
            "Ismailia",
            "Port Said",
            "Suez",
            "Assiut",
            "Smart Village",
        ],
    ),
    ("ER", "Eritrea", &["Asmera"]),
    ("ES", "Spain", &["Ceuta", "Canary", "Madrid"]),
    ("ET", "Ethiopia", &["Addis Ababa"]),
    ("FI", "Finland", &["Helsinki"]),
    ("FJ", "Fiji", &["Fiji"]),
    ("FR", "France", &["Paris"]),
    ("GA", "Gabon", &["Libreville"]),
    ("GB", "United Kingdom", &["London"]),
    ("GE", "Georgia", &["Tbilisi"]),
    ("GH", "Ghana", &["Accra"]),
    ("GM", "Gambia", &["Banjul"]),
    ("GN", "Guinea", &["Conakry"]),
    ("GQ", "Equatorial Guinea", &["Malabo"]),
    ("GR", "Greece", &["Athens"]),
    ("GT", "Guatemala", &["Guatemala"]),
    ("GW", "Guinea-Bissau", &["Bissau"]),
    ("HK", "Hong Kong SAR China", &["Hong Kong"]),
    ("HN", "Honduras", &["Tegucigalpa"]),
    ("HR", "Croatia", &["Zagreb"]),
    ("HT", "Haiti", &["Port-au-Prince"]),
    ("HU", "Hungary", &["Budapest"]),
    (
        "ID",
        "Indonesia",
        &["Jakarta", "Jayapura", "Makassar", "Pontianak"],
    ),
    ("IE", "Ireland", &["Dublin"]),
    ("IL", "Israel", &["Jerusalem"]),
    ("IN", "India", &["Calcutta"]),
    ("IQ", "Iraq", &["Baghdad"]),
    ("IR", "Iran", &["Tehran"]),
    ("IS", "Iceland", &["Reykjavik"]),
    ("IT", "Italy", &["Rome"]),
    ("JM", "Jamaica", &["Jamaica"]),
    ("JO", "Jordan", &["Amman"]),
    ("JP", "Japan", &["Tokyo"]),
    ("KE", "Kenya", &["Nairobi"]),
    ("KG", "Kyrgyzstan", &["Bishkek"]),
    ("KH", "Cambodia", &["Phnom Penh"]),
    ("KM", "Comoros", &["Comoro"]),
    ("KR", "South Korea", &["Seoul"]),
    ("KW", "Kuwait", &["Kuwait", "Kuwait City"]),
    (
        "KZ",
        "Kazakhstan",
        &[
            "Almaty",
            "Aqtau",
            "Aqtobe",
            "Atyrau",
            "Oral",
            "Qostanay",
            "Qyzylorda",
        ],
    ),
    ("LA", "Laos", &["Vientiane"]),
    ("LB", "Lebanon", &["Beirut"]),
    ("LI", "Liechtenstein", &["Vaduz"]),
    ("LK", "Sri Lanka", &["Colombo"]),
    ("LR", "Liberia", &["Monrovia"]),
    ("LS", "Lesotho", &["Maseru"]),
    ("LT", "Lithuania", &["Vilnius"]),
    ("LU", "Luxembourg", &["Luxembourg"]),
    ("LV", "Latvia", &["Riga"]),
    ("LY", "Libya", &["Tripoli"]),
    ("MA", "Morocco", &["Casablanca"]),
    ("MC", "Monaco", &["Monaco"]),
    ("MD", "Moldova", &["Chisinau"]),
    ("ME", "Montenegro", &["Podgorica"]),
    ("MG", "Madagascar", &["Antananarivo"]),
    ("MK", "North Macedonia", &["Skopje"]),
    ("ML", "Mali", &["Bamako"]),
    ("MM", "Myanmar (Burma)", &["Rangoon"]),
    ("MN", "Mongolia", &["Hovd", "Ulaanbaatar"]),
    ("MO", "Macao SAR China", &["Macau"]),
    ("MR", "Mauritania", &["Nouakchott"]),
    ("MT", "Malta", &["Malta"]),
    ("MU", "Mauritius", &["Mauritius"]),
    ("MV", "Maldives", &["Maldives"]),
    ("MW", "Malawi", &["Blantyre"]),
    (
        "MX",
        "Mexico",
        &[
            "Bahia Banderas",
            "Cancun",
            "Chihuahua",
            "Ciudad Juarez",
            "Hermosillo",
            "Matamoros",
            "Mazatlan",
            "Merida",
            "Mexico City",
            "Monterrey",
            "Ojinaga",
            "Tijuana",
        ],
    ),
    ("MY", "Malaysia", &["Kuala Lumpur", "Kuching"]),
    ("MZ", "Mozambique", &["Maputo"]),
    ("NA", "Namibia", &["Windhoek"]),
    ("NE", "Niger", &["Niamey"]),
    ("NG", "Nigeria", &["Lagos"]),
    ("NI", "Nicaragua", &["Managua"]),
    ("NL", "Netherlands", &["Amsterdam"]),
    ("NO", "Norway", &["Oslo"]),
    ("NP", "Nepal", &["Katmandu"]),
    ("NZ", "New Zealand", &["Auckland", "Chatham"]),
    ("OM", "Oman", &["Muscat"]),
    ("PA", "Panama", &["Panama"]),
    ("PE", "Peru", &["Lima"]),
    ("PG", "Papua New Guinea", &["Bougainville", "Port Moresby"]),
    ("PH", "Philippines", &["Manila"]),
    ("PK", "Pakistan", &["Karachi"]),
    ("PL", "Poland", &["Warsaw"]),
    ("PR", "Puerto Rico", &["Puerto Rico"]),
    ("PS", "Palestinian Territories", &["Gaza", "Hebron"]),
    ("PT", "Portugal", &["Azores", "Madeira", "Lisbon"]),
    ("PY", "Paraguay", &["Asuncion"]),
    ("QA", "Qatar", &["Qatar", "Doha"]),
    ("RO", "Romania", &["Bucharest"]),
    ("RS", "Serbia", &["Belgrade"]),
    ("RW", "Rwanda", &["Kigali"]),
    (
        "SA",
        "Saudi Arabia",
        &["Riyadh", "Jeddah", "Dammam", "Khobar"],
    ),
    ("SC", "Seychelles", &["Mahe"]),
    ("SD", "Sudan", &["Khartoum"]),
    ("SE", "Sweden", &["Stockholm"]),
    ("SG", "Singapore", &["Singapore"]),
    ("SI", "Slovenia", &["Ljubljana"]),
    ("SK", "Slovakia", &["Bratislava"]),
    ("SL", "Sierra Leone", &["Freetown"]),
    ("SM", "San Marino", &["San Marino"]),
    ("SN", "Senegal", &["Dakar"]),
    ("SO", "Somalia", &["Mogadishu"]),
    ("SS", "South Sudan", &["Juba"]),
    ("ST", "São Tomé & Príncipe", &["Sao Tome"]),
    ("SV", "El Salvador", &["El Salvador"]),
    ("SY", "Syria", &["Damascus"]),
    ("SZ", "Eswatini", &["Mbabane"]),
    ("TD", "Chad", &["Ndjamena"]),
    ("TG", "Togo", &["Lome"]),
    ("TH", "Thailand", &["Bangkok"]),
    ("TJ", "Tajikistan", &["Dushanbe"]),
    ("TL", "Timor-Leste", &["Dili"]),
    ("TM", "Turkmenistan", &["Ashgabat"]),
    ("TN", "Tunisia", &["Tunis"]),
    ("TR", "Türkiye", &["Istanbul"]),
    ("TT", "Trinidad & Tobago", &["Port of Spain"]),
    ("TW", "Taiwan", &["Taipei"]),
    ("TZ", "Tanzania", &["Dar es Salaam"]),
    ("UA", "Ukraine", &["Kiev", "Simferopol"]),
    ("UG", "Uganda", &["Kampala"]),
    (
        "US",
        "United States",
        &[
            "Adak",
            "Anchorage",
            "Boise",
            "Chicago",
            "Denver",
            "Detroit",
            "Indianapolis",
            "Juneau",
            "Los Angeles",
            "Louisville",
            "Menominee",
            "Metlakatla",
            "New York",
            "Nome",
            "Phoenix",
            "Sitka",
            "Yakutat",
            "Honolulu",
        ],
    ),
    ("UY", "Uruguay", &["Montevideo"]),
    ("UZ", "Uzbekistan", &["Samarkand", "Tashkent"]),
    ("VE", "Venezuela", &["Caracas"]),
    ("VN", "Vietnam", &["Saigon"]),
    ("XK", "Kosovo", &[]),
    ("YE", "Yemen", &["Aden"]),
    ("ZA", "South Africa", &["Johannesburg"]),
    ("ZM", "Zambia", &["Lusaka"]),
    ("ZW", "Zimbabwe", &["Harare"]),
];

static ARABIC_PLACES: LazyLock<HashMap<String, Vec<String>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../assets/locale/ar/places.json")).expect("place names")
});

const OPEN_TO_ALL: &[&str] = &["Remote", "Anywhere", "Worldwide", "Global"];

const JOB_WORDS: &str = "administrator analyst architect assistant associate consultant coordinator developer director engineer executive expert head intern junior lead manager officer operator principal representative senior specialist staff technician trainee";
const BUILDERS: [&str; 2] = ["engineer", "developer"];

fn country(place: &str) -> Option<&'static (&'static str, &'static str, &'static [&'static str])> {
    let place = fold(place);
    let code = ALIASES
        .iter()
        .find(|(alias, _)| *alias == place)
        .map(|(_, code)| *code);
    COUNTRIES.iter().find(|(known, name, _)| match code {
        Some(code) => *known == code,
        None => fold(name) == place || arabic_for(name, &place),
    })
}

fn arabic_for(key: &str, place: &str) -> bool {
    ARABIC_PLACES
        .get(key)
        .is_some_and(|names| names.iter().any(|name| fold(name) == place))
}

fn region(place: &str) -> Option<&'static (&'static str, &'static str, &'static [&'static str])> {
    country(place).or_else(|| {
        arabic_for("Oman as a region", &fold(place))
            .then(|| country("Oman"))
            .flatten()
    })
}

fn home_parts(home: &str) -> impl Iterator<Item = &str> {
    home.split([',', '\u{60c}', '/', '\u{b7}', '|'])
}

fn unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter(|value| seen.insert(value.clone()))
        .collect()
}

pub(super) fn scan_places(regions: &[String], home: &str) -> Vec<String> {
    let found: Vec<_> = regions
        .iter()
        .filter_map(|place| region(place))
        .chain(home_parts(home).filter_map(country))
        .collect();
    let wider = AREAS
        .iter()
        .filter(|(_, list)| {
            found
                .iter()
                .any(|(code, _, _)| list.split(' ').any(|listed| listed == *code))
        })
        .flat_map(|(labels, _)| labels.iter());
    let own: Vec<&str> = found
        .iter()
        .flat_map(|(_, name, cities)| std::iter::once(name).chain(cities.iter()))
        .copied()
        .collect();
    let arabic = own
        .iter()
        .filter_map(|place| ARABIC_PLACES.get(*place))
        .flatten()
        .cloned();
    unique(
        regions.iter().cloned().chain(
            own.iter()
                .chain(OPEN_TO_ALL)
                .chain(wider)
                .map(|place| place.to_string())
                .chain(arabic),
        ),
    )
}

pub(super) fn scan_location_filter(regions: &[String], home: &str) -> Value {
    let allow = scan_places(regions, home);
    let mut filter = json!({ "allow": allow, "remote_title_fallback": false });
    let named: Vec<String> = regions
        .iter()
        .map(String::as_str)
        .chain(home_parts(home))
        .map(fold)
        .collect();
    let typed: Vec<&str> = regions
        .iter()
        .filter_map(|place| region(place))
        .map(|(code, _, _)| *code)
        .collect();
    let own: HashSet<&str> = COUNTRIES
        .iter()
        .filter(|(code, _, cities)| {
            typed.contains(code)
                || named.iter().any(|place| {
                    country(place).is_some_and(|found| found.0 == *code)
                        || cities.iter().any(|city| fold(city) == *place)
                        || AREAS.iter().any(|(labels, list)| {
                            labels.iter().any(|label| fold(label) == *place)
                                && list.split(' ').any(|listed| listed == *code)
                        })
                })
        })
        .map(|(code, _, _)| *code)
        .collect();
    if own.is_empty() {
        return filter;
    }
    let kept: Vec<&String> = allow
        .iter()
        .filter(|place| !OPEN_TO_ALL.iter().any(|open| fold(open) == fold(place)))
        .collect();
    let names = COUNTRIES
        .iter()
        .filter(|(code, _, _)| !own.contains(code))
        .flat_map(|(_, name, cities)| std::iter::once(name).chain(cities.iter()))
        .map(|name| name.to_string())
        .chain(
            AREAS
                .iter()
                .flat_map(|(labels, _)| labels.iter())
                .filter(|label| {
                    !AREAS.iter().any(|(labels, list)| {
                        labels.contains(label) && list.split(' ').any(|code| own.contains(code))
                    })
                })
                .map(|label| label.to_string()),
        )
        .chain(
            ALIASES
                .iter()
                .filter(|(_, code)| !own.contains(code))
                .map(|(alias, _)| match alias.len() {
                    ..=3 => alias.to_uppercase(),
                    _ => alias.to_string(),
                }),
        );
    let arabic = names
        .clone()
        .filter_map(|name| ARABIC_PLACES.get(&name))
        .flatten()
        .cloned();
    let block = unique(
        names
            .chain(arabic)
            .filter(|name| !(kept.contains(&name) || own.contains("US") && name == "Georgia")),
    );
    filter["always_allow"] = json!(kept);
    filter["block"] = json!(block);
    filter
}

pub(super) fn scan_titles(roles: &[String]) -> Vec<String> {
    static SPECIFIC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\p{Ll}\p{Lu}|^[\p{Lu}0-9+#.]{2,}$").expect("title pattern"));
    let job_word = |word: &str| {
        JOB_WORDS
            .split(' ')
            .any(|known| known == word.to_lowercase())
    };
    unique(roles.iter().flat_map(|role| {
        let (kind, work): (Vec<&str>, Vec<&str>) = role
            .split(|character: char| character.is_whitespace() || "/,()".contains(character))
            .filter(|word| !word.is_empty())
            .partition(|word| job_word(word));
        let mut titles = vec![role.clone()];
        let Some(first) = work.first() else {
            return titles;
        };
        let specific = work.len() > 1 || SPECIFIC.is_match(first);
        match kind.last() {
            Some(last) if !specific => {
                let kinds = if BUILDERS.contains(&last.to_lowercase().as_str()) {
                    BUILDERS.to_vec()
                } else {
                    vec![*last]
                };
                titles.extend(kinds.iter().map(|name| format!("{first} + {name}")));
            }
            _ => titles.push(work.join(" + ")),
        }
        titles
    }))
}

#[cfg(test)]
mod tests {
    use super::{scan_location_filter, scan_places, scan_titles};
    use regex::Regex;
    use serde_json::Value;

    fn list(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn a_scan_keeps_the_job_cities_of_egypt_and_the_gulf_in_both_languages() {
        let arabic: std::collections::HashMap<String, Vec<String>> =
            serde_json::from_str(include_str!("../../assets/locale/ar/places.json")).unwrap();
        let egypt = scan_places(&list(&["Egypt"]), "");
        for city in [
            "Egypt",
            "Cairo",
            "New Cairo",
            "Giza",
            "6th of October",
            "Alexandria",
            "Mansoura",
            "Tanta",
            "Ismailia",
            "Port Said",
            "Suez",
            "Assiut",
            "Smart Village",
        ] {
            assert!(egypt.contains(&city.to_string()), "{city}");
            assert!(!arabic[city].is_empty(), "{city}");
            for name in &arabic[city] {
                assert!(egypt.contains(name), "{city}");
            }
        }
        for (country, cities) in [
            (
                "Saudi Arabia",
                &["Riyadh", "Jeddah", "Dammam", "Khobar"][..],
            ),
            ("UAE", &["Abu Dhabi", "Dubai", "Sharjah"][..]),
            ("Qatar", &["Doha"][..]),
            ("Kuwait", &["Kuwait City"][..]),
            ("Bahrain", &["Manama"][..]),
            ("Oman", &["Muscat"][..]),
        ] {
            let places = scan_places(&list(&[country]), "");
            for city in cities {
                assert!(places.contains(&city.to_string()), "{city}");
                for name in &arabic[*city] {
                    assert!(places.contains(name), "{city}");
                }
            }
            assert!(!arabic["Cairo"].iter().any(|name| places.contains(name)));
        }
        assert!(
            scan_places(&list(&["Germany"]), "")
                .iter()
                .all(|place| place.is_ascii())
        );
    }

    fn passes(filter: &Value, location: &str) -> bool {
        let named = |key: &str| {
            filter[key].as_array().is_some_and(|words| {
                words.iter().filter_map(Value::as_str).any(|word| {
                    let code =
                        word.len() == 2 && word.bytes().all(|byte| byte.is_ascii_uppercase());
                    let flag = if code { "" } else { "(?i)" };
                    let edged = format!(r"{flag}(?:^|[^\p{{L}}\p{{N}}]){}", regex::escape(word));
                    let end = if word.ends_with('.') {
                        ""
                    } else {
                        r"(?:$|[^\p{L}\p{N}])"
                    };
                    Regex::new(&(edged + end)).unwrap().is_match(location)
                })
            })
        };
        named("always_allow") || !named("block") && named("allow")
    }

    #[test]
    fn a_remote_job_for_another_country_does_not_pass_the_scan() {
        let egypt = scan_location_filter(&list(&["Egypt", "Remote"]), "Cairo, Egypt");
        let two = scan_location_filter(&list(&["Egypt", "Germany"]), "");
        let gulf = scan_location_filter(&list(&["GCC"]), "");
        for (filter, location, kept) in [
            (&egypt, "Brazil; Remote", false),
            (&egypt, "Remote - US", false),
            (&egypt, "France (Remote)", false),
            (&egypt, "Remote (London)", false),
            (&egypt, "Remote, Saudi Arabia", false),
            (&egypt, "Remote", true),
            (&egypt, "Worldwide", true),
            (&egypt, "Anywhere", true),
            (&egypt, "Remote, join us", true),
            (&egypt, "Remote, Egypt / Germany", true),
            (&egypt, "Remote - EMEA", true),
            (&egypt, "MENA (Remote)", true),
            (&egypt, "Middle East, Remote", true),
            (&egypt, "Remote, Africa", true),
            (&egypt, "Remote - Europe", false),
            (&egypt, "Remote (LATAM)", false),
            (&egypt, "APAC, Remote", false),
            (&egypt, "Remote - GCC", false),
            (&egypt, "Remote - Europe / EMEA", true),
            (&two, "Remote - Germany", true),
            (&two, "Remote, Egypt", true),
            (&two, "Remote - US", false),
            (&gulf, "Remote - Saudi Arabia", true),
            (&gulf, "Remote - GCC", true),
            (&gulf, "Remote - India", false),
        ] {
            assert_eq!(passes(filter, location), kept, "{location}");
        }
        assert!(
            scan_location_filter(&list(&["Synthetic City"]), "")
                .get("block")
                .is_none()
        );
    }

    #[test]
    fn a_country_typed_in_arabic_is_recognised() {
        let arabic: std::collections::HashMap<String, Vec<String>> =
            serde_json::from_str(include_str!("../../assets/locale/ar/places.json")).unwrap();
        for (name, city) in [
            ("Egypt", "Cairo"),
            ("Saudi Arabia", "Riyadh"),
            ("United Arab Emirates", "Dubai"),
            ("Qatar", "Doha"),
            ("Kuwait", "Kuwait City"),
            ("Bahrain", "Manama"),
            ("Oman", "Muscat"),
        ] {
            let typed = arabic[name][0].clone();
            assert!(
                scan_places(std::slice::from_ref(&typed), "").contains(&city.to_string()),
                "{name}"
            );
            let filter = scan_location_filter(&[typed], "");
            assert!(!passes(&filter, "Remote - Brazil"), "{name}");
            assert!(passes(&filter, &format!("Remote - {city}")), "{name}");
        }
        let amman = arabic["Oman as a region"][0].clone();
        let muscat = "Muscat".to_string();
        assert!(scan_places(std::slice::from_ref(&amman), "").contains(&muscat));
        assert!(!scan_places(&[], &amman).contains(&muscat));
    }

    #[test]
    fn a_scan_keeps_city_jobs_and_other_spellings_of_a_role() {
        let egypt = scan_places(&list(&["Egypt", "Remote"]), "Egypt");
        for place in [
            "Egypt",
            "Cairo",
            "Remote",
            "Anywhere",
            "Middle East",
            "Africa",
            "EMEA",
        ] {
            assert!(egypt.contains(&place.to_string()), "{place}");
        }
        for place in ["Europe", "Berlin", "Latin America", "APAC"] {
            assert!(!egypt.contains(&place.to_string()), "{place}");
        }
        assert!(
            scan_places(&list(&["Remote"]), "Synthetic City, Brazil")
                .contains(&"Latin America".to_string())
        );
        assert!(scan_places(&list(&["uk"]), "").contains(&"Europe".to_string()));
        assert_eq!(
            scan_places(&list(&["Synthetic City"]), ""),
            list(&[
                "Synthetic City",
                "Remote",
                "Anywhere",
                "Worldwide",
                "Global"
            ])
        );
        let titles = scan_titles(&list(&[
            "DevOps Engineer",
            "Cloud Engineer",
            "Site Reliability Engineer",
        ]));
        for title in ["DevOps", "Site + Reliability", "Cloud + developer"] {
            assert!(titles.contains(&title.to_string()), "{title}");
        }
        assert!(!titles.contains(&"Cloud".to_string()));
        assert_eq!(scan_titles(&list(&["Engineer"])), list(&["Engineer"]));
    }
}
