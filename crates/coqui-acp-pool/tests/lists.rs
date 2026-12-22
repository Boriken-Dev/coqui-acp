//! A list of strategies applied in order, and the whole order `rank` answers.

#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "tests run on std"
)]

mod support;

use coqui_acp_pool::{
    Ask, Member, Memory, Pool, PoolIssue, Reason, Standing, Strategies, Strategy, check_strategies,
    rank,
};
use support::{NOW, exhausted, take, used};

fn start() -> Ask<'static> {
    Ask::new(NOW)
}

fn members(pool: Pool<()>, specs: &[(&str, i32)]) -> Pool<()> {
    specs.iter().fold(pool, |pool, (id, priority)| {
        pool.member(Member::new(*id, ()).priority(*priority))
    })
}

fn order(pool: &Pool<()>, standings: &[Standing]) -> Vec<String> {
    rank(pool, &Memory::new(), standings, &start())
        .order
        .into_iter()
        .map(|each| each.member)
        .collect()
}

const LISTS: [&[Strategy]; 5] = [
    &[Strategy::Priority],
    &[Strategy::Priority, Strategy::Headroom],
    &[Strategy::Priority, Strategy::LeastRecent],
    &[Strategy::Headroom, Strategy::Priority],
    &[Strategy::Priority, Strategy::RoundRobin],
];

#[test]
fn the_names_round_trip_in_every_form_and_a_refusal_names_the_word() {
    for list in LISTS {
        let list: Strategies = list.iter().copied().collect();
        assert_eq!(list.to_string().parse::<Strategies>(), Ok(list.clone()));
        let names: Vec<String> = list.as_slice().iter().map(ToString::to_string).collect();
        assert_eq!(Strategies::from_names(&names), Ok(list));
    }
    let list: Strategies = "priority, headroom".parse().expect("two names");
    assert_eq!(list.as_slice(), [Strategy::Priority, Strategy::Headroom]);
    assert_eq!(list.to_string(), "priority,headroom");
    assert_eq!(
        "least_recent".parse::<Strategies>(),
        Ok(Strategy::LeastRecent.into())
    );
    assert!(
        "".parse::<Strategies>()
            .expect("empty")
            .as_slice()
            .is_empty()
    );
    let refused = "priority,fastest"
        .parse::<Strategies>()
        .expect_err("no such word");
    assert_eq!(refused.word, "fastest");
    let message = refused.to_string();
    assert!(message.contains("fastest"), "{message}");
    for name in ["priority", "headroom", "round_robin", "least_recent"] {
        assert!(message.contains(name), "{message}");
    }
    assert_eq!(
        Strategies::from_names(["headroom", "listed"])
            .expect_err("no")
            .word,
        "listed"
    );
}

#[test]
fn a_list_orders_in_turn_and_an_empty_one_is_the_default() {
    assert_eq!(Pool::<()>::new("p").strategies, [Strategy::Priority]);
    let standings = [used(700), used(200), used(450)];
    let specs = [("a", 1), ("b", 1), ("c", 1)];
    let empty = members(Pool::new("p").strategies([]), &specs);
    assert_eq!(order(&empty, &standings), ["a", "b", "c"]);
    let one = members(Pool::new("p").strategy(Strategy::Headroom), &specs);
    assert_eq!(order(&one, &standings), ["b", "c", "a"]);
    assert_eq!(one.strategies, [Strategy::Headroom]);
}

#[test]
fn the_checks_name_a_strategy_twice_and_a_round_robin_that_is_not_last() {
    use Strategy::{Headroom, LeastRecent, Priority, RoundRobin};
    for fine in [
        &[][..],
        &[RoundRobin],
        &[Priority, Headroom, LeastRecent],
        &[Priority, RoundRobin],
    ] {
        assert_eq!(check_strategies(fine), Ok(()), "{fine:?}");
    }
    assert_eq!(
        check_strategies(&[Priority, Headroom, Priority]),
        Err(PoolIssue::StrategyNamedTwice(Priority))
    );
    assert_eq!(
        check_strategies(&[RoundRobin, Priority]),
        Err(PoolIssue::RoundRobinNotLast)
    );
}

#[test]
fn equal_priorities_take_the_least_used_first() {
    let pool = members(
        Pool::new("p").strategies([Strategy::Priority, Strategy::Headroom]),
        &[("a", 1), ("b", 1), ("c", 1)],
    );
    let standings = [used(700), used(200), used(450)];
    assert_eq!(
        take(&pool, &mut Memory::new(), &standings, &start()).member,
        "b"
    );
    assert_eq!(order(&pool, &standings), ["b", "c", "a"]);
    // The default order empties the first listed.
    let listed = members(Pool::new("p"), &[("a", 1), ("b", 1), ("c", 1)]);
    assert_eq!(
        take(&listed, &mut Memory::new(), &standings, &start()).member,
        "a"
    );
}

#[test]
fn unknown_usage_counts_as_the_setting_and_is_never_first_for_being_unknown() {
    let pool = members(
        Pool::new("p").strategies([Strategy::Priority, Strategy::Headroom]),
        &[("known_low", 0), ("unknown", 0), ("known_high", 0)],
    );
    // 500 permille by default: between 100 and 900.
    let standings = [used(100), Standing::new(), used(900)];
    assert_eq!(
        order(&pool, &standings),
        ["known_low", "unknown", "known_high"]
    );
    // Below the unknown's 500 it goes first only because it is less used.
    let standings = [used(600), Standing::new(), used(900)];
    assert_eq!(
        order(&pool, &standings),
        ["unknown", "known_low", "known_high"]
    );
    let ranking = rank(&pool, &Memory::new(), &standings, &start());
    assert!(!ranking.order[0].usage_known);
    assert!(ranking.order[1].usage_known);
}

#[test]
fn a_lower_priority_is_taken_only_when_every_higher_one_is_out_whatever_its_usage() {
    // Every list that names priority first: a list that measures use first is not held to it.
    for list in LISTS.iter().filter(|list| list[0] == Strategy::Priority) {
        let pool = members(
            Pool::new("p").strategies(list.iter().copied()),
            &[("low", 0), ("high_a", 5), ("high_b", 5)],
        );
        let mut standings = vec![used(0), used(990), used(990)];
        assert_eq!(
            take(&pool, &mut Memory::new(), &standings, &start()).member,
            "high_a",
            "{list:?}"
        );
        standings[1] = exhausted(NOW + 60);
        assert_eq!(
            take(&pool, &mut Memory::new(), &standings, &start()).member,
            "high_b",
            "{list:?}"
        );
        standings[2] = exhausted(NOW + 60);
        assert_eq!(
            take(&pool, &mut Memory::new(), &standings, &start()).member,
            "low",
            "{list:?}"
        );
    }
}

#[test]
fn equal_priorities_take_the_member_used_longest_ago_first() {
    let pool = members(
        Pool::new("p").strategies([Strategy::Priority, Strategy::LeastRecent]),
        &[("a", 2), ("b", 2), ("c", 2), ("d", 1)],
    );
    let standings = [
        Standing::new().last_used(NOW - 10),
        Standing::new().last_used(NOW - 500),
        Standing::new(),
        Standing::new(),
    ];
    // Never used goes first, then the oldest; the lower priority is last whatever its use.
    assert_eq!(order(&pool, &standings), ["c", "b", "a", "d"]);
    // What the memory recorded counts like the standing's own report.
    let mut memory = Memory::new();
    memory.took("p", "c", NOW - 1);
    let names: Vec<String> = rank(&pool, &memory, &standings, &start())
        .order
        .into_iter()
        .map(|each| each.member)
        .collect();
    assert_eq!(names, ["b", "a", "c", "d"]);
}

#[test]
fn a_list_after_priority_orders_exactly_as_the_strategy_of_its_name_within_the_tie() {
    let standings = [
        used(300).active(2).last_used(NOW - 5),
        used(300).active(1).last_used(NOW - 9),
        used(300).active(1).last_used(NOW - 2),
        used(100),
    ];
    for strategy in [Strategy::Headroom, Strategy::LeastRecent] {
        let tied = members(
            Pool::new("p").strategies([Strategy::Priority, strategy]),
            &[("a", 0), ("b", 0), ("c", 0), ("d", 0)],
        );
        let named = members(
            Pool::new("p").strategy(strategy),
            &[("a", 0), ("b", 0), ("c", 0), ("d", 0)],
        );
        assert_eq!(
            order(&tied, &standings),
            order(&named, &standings),
            "{strategy}"
        );
    }
}

#[test]
fn the_first_strategy_decides_and_the_later_ones_only_settle_its_ties() {
    // Headroom first: the least used wins whatever the priority; priority settles equal use.
    let pool = members(
        Pool::new("p").strategies([Strategy::Headroom, Strategy::Priority]),
        &[("a", 1), ("b", 9), ("c", 5), ("d", 0)],
    );
    let standings = [used(300), used(300), used(300), used(100)];
    assert_eq!(order(&pool, &standings), ["d", "b", "c", "a"]);
}

#[test]
fn round_robin_last_rotates_among_the_ties_of_the_ones_before_it() {
    let pool = members(
        Pool::new("p").strategies([Strategy::Priority, Strategy::RoundRobin]),
        &[("a", 1), ("b", 1), ("c", 1), ("low", 0)],
    );
    let mut memory = Memory::new();
    let first = take(&pool, &mut memory, &[], &start());
    assert_eq!(first.member, "a");
    let second = take(&pool, &mut memory, &[], &start());
    assert_eq!(second.member, "b");
    let names: Vec<String> = rank(&pool, &memory, &[], &start())
        .order
        .into_iter()
        .map(|each| each.member)
        .collect();
    assert_eq!(names, ["c", "a", "b", "low"]);
}

#[test]
fn a_member_that_cannot_serve_is_skipped_with_its_reason_and_the_order_holds_the_rest() {
    let pool = Pool::new("p")
        .strategies([Strategy::Priority, Strategy::Headroom])
        .member(Member::new("full", ()).priority(3).max_concurrent(1))
        .member(Member::new("spent", ()).priority(3))
        .member(Member::new("banned", ()).priority(3))
        .member(Member::new("down", ()).priority(3))
        .member(Member::new("open", ()).priority(3))
        .member(Member::new("spare", ()));
    let standings = [
        Standing::new().active(1),
        exhausted(NOW + 90),
        Standing::new().limited_until(NOW + 30),
        Standing::new().unavailable("not signed in"),
        used(400),
        Standing::new(),
    ];
    let ranking = rank(&pool, &Memory::new(), &standings, &start());
    let names: Vec<&str> = ranking
        .order
        .iter()
        .map(|each| each.member.as_str())
        .collect();
    assert_eq!(names, ["open", "spare"]);
    assert_eq!(ranking.order[0].index, 4);
    let skipped: Vec<&str> = ranking
        .skipped
        .iter()
        .map(|each| each.member.as_str())
        .collect();
    assert_eq!(skipped, ["full", "spent", "banned", "down"]);
    assert!(matches!(
        ranking.skipped[0].reason,
        Reason::AtCapacity { .. }
    ));
    assert!(matches!(ranking.skipped[1].reason, Reason::UsedUp { .. }));
    assert!(matches!(ranking.skipped[2].reason, Reason::Refused { .. }));
    assert!(matches!(ranking.skipped[3].reason, Reason::Unavailable(_)));
    assert_eq!(ranking.soonest, Some(NOW + 30));
    // `decide` agrees on what it takes and on what it leaves.
    let chosen = take(&pool, &mut Memory::new(), &standings, &start());
    assert_eq!(chosen.member, "open");
    assert_eq!(chosen.skipped, ranking.skipped);
}

#[test]
fn a_pool_with_nobody_able_has_an_empty_order_and_the_soonest_refill_decide_reports() {
    let pool = members(Pool::new("p"), &[("a", 0), ("b", 0)]);
    let standings = [exhausted(NOW + 500), exhausted(NOW + 200)];
    let ranking = rank(&pool, &Memory::new(), &standings, &start());
    assert!(ranking.order.is_empty());
    assert_eq!(ranking.skipped.len(), 2);
    let none = coqui_acp_pool::decide(&pool, &mut Memory::new(), &standings, &start())
        .expect_err("none can serve");
    assert_eq!(ranking.soonest, none.soonest);
    assert_eq!(ranking.soonest, Some(NOW + 200));
}

#[test]
fn rank_changes_nothing() {
    let pool = members(
        Pool::new("p").strategy(Strategy::RoundRobin),
        &[("a", 0), ("b", 0), ("c", 0)],
    );
    let mut memory = Memory::new();
    take(&pool, &mut memory, &[], &start());
    let before = memory.export();
    let first = rank(&pool, &memory, &[], &start());
    let again = rank(&pool, &memory, &[], &start());
    assert_eq!(first, again);
    assert_eq!(memory.export(), before);
    // The cursor is where `decide` left it: the next in turn is first.
    assert_eq!(first.order[0].member, "b");
}
