//! Deterministic fragment grammars shared by the rule-parser tests.

use std::panic::{AssertUnwindSafe, catch_unwind};

const SEEDS: u64 = 3200;

pub(crate) struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub(crate) fn coin(&mut self) -> bool {
        self.below(2) == 0
    }

    pub(crate) fn pick<'a>(&mut self, fragments: &'a [&str]) -> &'a str {
        fragments[self.below(fragments.len())]
    }

    pub(crate) fn fragments(&mut self, fragments: &[&str], separator: &str) -> String {
        let count = self.below(6);
        (0..count)
            .map(|_| self.pick(fragments))
            .collect::<Vec<_>>()
            .join(separator)
    }
}

pub(crate) fn cases(mut check: impl FnMut(u64, &mut Rng)) {
    for seed in 0..SEEDS {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let result = catch_unwind(AssertUnwindSafe(|| check(seed, &mut rng)));
        assert!(result.is_ok(), "rule parser fuzz seed {seed}");
    }
}

pub(crate) fn regex_pattern(seed: u64, rng: &mut Rng) -> String {
    const EDGE_PATTERNS: &[&str] = &[
        "",
        "[",
        "(",
        "\\",
        "a{999999999999999999999}",
        "(a+)+$",
        "(a|aa)+$",
        r"(?<v>[0-9]+)|(?P<v>[a-z]+)",
        r"\p{Greek}+",
        "a{1000000}",
    ];
    if let Some(pattern) = EDGE_PATTERNS.get(seed as usize) {
        return (*pattern).into();
    }
    if seed == EDGE_PATTERNS.len() as u64 {
        return "(".repeat(1024);
    }
    if seed == EDGE_PATTERNS.len() as u64 + 1 {
        return "x".repeat(32_768);
    }
    rng.fragments(
        &[
            "a", "界", "[", "]", "(", ")", "?", "*", "+", "|", "^", "$", "\\", "[0-9]", "{2,4}",
            "(?<v>", "(?:", ".",
        ],
        "",
    )
}

pub(crate) fn arbitrary_text(seed: u64, rng: &mut Rng) -> String {
    match seed {
        0 => String::new(),
        1 => " \t\n\u{2003}".into(),
        5 | 6 => format!("{}!", "a".repeat(4096)),
        11 => "界".repeat(8192),
        _ => rng.fragments(
            &[
                " ",
                "\n",
                "[42]",
                "Inbox",
                "https://",
                "例.example",
                "a",
                "?",
                "/",
                "é",
                "🦀",
                "\0",
                "\u{200d}",
            ],
            "",
        ),
    }
}
