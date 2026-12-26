//! Sector Control (`sc_plan`, `sc_think`): each company shares its pilots between the control points; those left over attack one guarded point
//! together.

use super::{
    Battle, Body, FINISH, HIT_SEC, Mind, Plan, REGROUP_MIN, Role, Unit, View, clamp, json,
};
use crate::crowd::Crowd;
use crate::number;
use crate::playstyle::Domain;
use lo_core::PlayerId;
use lo_game::team_match::Front;
use lo_world::Pos;
use std::collections::HashMap;

/// Pilots sent to a point nobody holds against them.
const CAPTURE_MIN: i64 = 2;
/// Enemies this far outside of a point count there.
const CONTEST_NEAR: f64 = 900.0;
/// What the point a pilot already has costs it.
const KEEP: f64 = 0.6;
/// The plan plays for the points this long before the tickets melt faster.
const LATE_EARLY: f64 = 120.0;
/// It leaves the start area with this share of its hull.
const REPAIRED: f64 = 0.92;
const CHASE_EXTRA: f64 = 1400.0;
/// A contested point this far is worth a speed ability.
const SPEED_FAR: f64 = 3000.0;
/// A decided push is kept this long; it gathers this far outside of the point, and goes in at the latest after that.
const PUSH_MIN_SEC: f64 = 35.0;
const PUSH_STAGE: f64 = 700.0;
const PUSH_STAGE_SEC: f64 = 20.0;
/// This long a flight weighs as much as one more defender.
const PUSH_TRAVEL: f64 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Take,
    Defend,
    Guard,
    Push,
    /// A cloaked pilot does not count at a point.
    Hunt,
}

/// A point, and what to do there.
pub(super) type Task = (usize, Kind);

#[derive(Clone, Copy, Debug)]
struct Push {
    point: usize,
    since: f64,
    go: bool,
    rally: Pos,
}

/// Who goes where, and whom each side shoots at each point.
#[derive(Clone, Debug, Default)]
pub(super) struct Orders {
    tasks: HashMap<u64, Task>,
    focus: HashMap<(usize, usize), u64>,
    owners: Vec<i64>,
    push: HashMap<usize, Push>,
}

impl Orders {
    fn point_of(&self, uid: u64) -> Option<usize> {
        self.tasks.get(&uid).map(|t| t.0)
    }
}

struct Job {
    weight: f64,
    point: usize,
    need: i64,
    kind: Kind,
    foes: i64,
    /// Too many enemies there.
    lost: bool,
}

fn spot((x, y): (f64, f64)) -> Pos {
    Pos::new(x, y)
}

fn least(all: impl Iterator<Item = usize>, by: impl Fn(usize) -> f64) -> Option<usize> {
    all.min_by(|a, b| by(*a).total_cmp(&by(*b)))
}

impl Mind {
    /// `adopt`: it follows a changed order after its own reaction.
    fn adopt(&mut self, task: Option<Task>, now: f64, delay: impl FnOnce() -> f64) -> Option<Task> {
        if task == self.task {
            self.next = None;
            return task;
        }
        if self.task.is_none() {
            (self.task, self.next) = (task, None);
            return task;
        }
        let when = match self.next {
            Some((next, when)) if next == task => when,
            _ => now + delay(),
        };
        self.next = Some((task, when));
        if now >= when {
            (self.task, self.next) = (task, None);
        }
        self.task
    }
}

impl Crowd {
    /// The damage bonus of its company, while it is behind.
    pub(in crate::ship) fn underdog(&self, i: usize) -> f64 {
        let hero = self.battle_of(i);
        let front = hero.and_then(|h| self.battles[&h].front.as_ref());
        let at = (self.bots[i].company() - 1).clamp(0, 2) as usize;
        front.map_or(0.0, |f| f.bonus[at])
    }

    /// `sc_plan`.
    pub(super) fn assign(
        &mut self,
        b: &Battle,
        front: &Front,
        units: &[Unit],
        roles: &HashMap<u64, Role>,
        was: Option<&Orders>,
        now: f64,
    ) -> Orders {
        let none = Orders::default();
        let old = was.unwrap_or(&none);
        let mut out = Orders {
            owners: front.points.iter().map(|s| s.owner).collect(),
            ..Orders::default()
        };
        // Each point's pilots, by side: inside, and near.
        let count = |at: Pos, r: f64| -> Vec<i64> {
            let mut n = vec![0; b.sides.len()];
            for u in units.iter().filter(|u| !u.hidden) {
                n[u.side] += i64::from(u.at.distance(at) <= r);
            }
            n
        };
        let points = front.points.iter().map(|s| {
            let at = spot(s.at);
            let r = front.radius;
            (count(at, r), count(at, r + CONTEST_NEAR))
        });
        let around: Vec<(Vec<i64>, Vec<i64>)> = points.collect();
        if was.is_some() {
            self.call_points(b, front, units, old, now);
        }
        let held = |c: i64| front.held.iter().find(|h| h.0 == c).map_or(0, |h| h.1);
        let tickets = |c: i64| front.tickets[(c - 1).clamp(0, 2) as usize];
        let rank = |c: i64| (held(c), tickets(c));
        let order = |a: &i64, b: &i64| {
            let (a, b) = (rank(*a), rank(*b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        };
        let live = || front.held.iter().map(|h| h.0);
        // the first of equals
        let lead = front.held.iter().rev().map(|h| h.0).max_by(order);
        let last = live().min_by(order);
        for c in live() {
            let side = b.side(c);
            let side_state = Standing {
                late: now >= front.late_at - LATE_EARLY,
                held: held(c),
                top: live().filter(|o| *o != c).map(held).max().unwrap_or(0),
                tickets: tickets(c),
                most: live().filter(|o| *o != c).map(tickets).fold(0.0, f64::max),
                bonus: front.bonus[(c - 1).clamp(0, 2) as usize] > 0.0,
                lead,
                last,
            };
            self.assign_side(
                b,
                front,
                units,
                roles,
                old,
                &around,
                (c, side),
                &side_state,
                now,
                &mut out,
            );
        }
        for side in 0..b.sides.len() {
            for (i, s) in front.points.iter().enumerate() {
                let reach = front.radius + 300.0;
                let near =
                    |u: &&Unit| u.side != side && !u.hidden && u.at.distance(spot(s.at)) <= reach;
                // a healer first, then the weakest
                let worth = |u: &Unit| {
                    let heals = roles.get(&u.uid) == Some(&Role::Healer);
                    u.ratio * u.power - if heals { 1e9 } else { 0.0 }
                };
                let foes = units.iter().filter(near);
                if let Some(u) = foes.min_by(|a, b| worth(a).total_cmp(&worth(b))) {
                    out.focus.insert((side, i), u.uid);
                }
            }
        }
        out
    }

    /// A word about a point taken or lost, from the nearest pilot.
    fn call_points(&mut self, b: &Battle, front: &Front, units: &[Unit], old: &Orders, now: f64) {
        for (i, s) in front.points.iter().enumerate() {
            let was = old.owners.get(i).copied().unwrap_or(0);
            if s.owner == was {
                continue;
            }
            for (c, what) in [(s.owner, "point_taken"), (was, "point_lost")] {
                let mine = units.iter().filter(|u| c != 0 && u.side == b.side(c));
                let near = |u: &&Unit| u.at.distance(spot(s.at));
                let first = mine
                    .filter(|u| u.bot.is_some())
                    .min_by(|a, b| near(a).total_cmp(&near(b)));
                if let Some(bot) = first.and_then(|u| u.bot) {
                    self.bots[bot].tell_about(what, json!({"point": i + 1}), now);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn assign_side(
        &mut self,
        b: &Battle,
        front: &Front,
        units: &[Unit],
        roles: &HashMap<u64, Role>,
        old: &Orders,
        around: &[(Vec<i64>, Vec<i64>)],
        (c, side): (i64, usize),
        st: &Standing,
        now: f64,
        out: &mut Orders,
    ) {
        let ahead = st.held > st.top && st.tickets >= st.most;
        let behind = st.held < st.top || st.held == st.top && st.tickets < st.most;
        let bleeding = st.held < st.top && (st.late || st.tickets < st.most * 0.8);
        let bonus = i64::from(st.bonus);
        let foes_near = |i: usize| -> i64 {
            let others = around[i].1.iter().enumerate();
            others
                .filter(|o| o.0 != side)
                .map(|o| *o.1)
                .max()
                .unwrap_or(0)
        };
        let hero = units.iter().find(|u| u.bot.is_none() && u.side == side);
        let near_hero = |i: &usize| {
            let at = spot(front.points[*i].at);
            hero.is_some_and(|h| h.at.distance(at) <= front.radius + 800.0)
        };
        let hero_at = (0..front.points.len()).rfind(near_hero);
        let mut jobs: Vec<Job> = Vec::new();
        for (point, s) in front.points.iter().enumerate() {
            let foes = foes_near(point);
            let mut job = |weight: f64, need: i64, kind: Kind| {
                jobs.push(Job {
                    weight,
                    point,
                    need,
                    kind,
                    foes,
                    lost: false,
                });
            };
            if s.owner == c {
                if foes > 0 {
                    // one more than those inside, one to watch those who only pass
                    let inside = around[point].0.iter().enumerate();
                    let inside = inside.filter(|o| o.0 != side).map(|o| *o.1).max();
                    job(
                        3.0 - 0.05 * foes as f64,
                        inside.unwrap_or(0) + 1,
                        Kind::Defend,
                    );
                } else if ahead && !bleeding {
                    job(1.0, 1, Kind::Guard);
                }
                continue;
            }
            if s.owner != 0 && foes > 0 && Some(point) != hero_at {
                // guarded: the push, not one after the other
                continue;
            }
            let mut need = if foes > 0 {
                foes + 1 - bonus
            } else {
                CAPTURE_MIN
            };
            let mut weight = if s.owner != 0 { 2.5 } else { 2.2 } - 0.2 * foes as f64;
            if s.gains == c && s.progress > 0.0 {
                weight += 0.3;
            }
            if st.late && !ahead {
                weight += 0.5;
            }
            if Some(point) == hero_at {
                // the player went for it: some join
                (weight, need) = if foes > 0 {
                    (5.0, need.max(2))
                } else {
                    (4.0, (need - 1).max(2))
                };
            }
            job(weight, need.max(1), Kind::Take);
        }
        let mine: Vec<&Unit> = units
            .iter()
            .filter(|u| u.side == side && u.bot.is_some())
            .collect();
        let fit = |u: &&&Unit| {
            let Some(bot) = u.bot.map(|i| &self.bots[i]) else {
                return false;
            };
            let repair = bot.body.as_ref().is_some_and(|b| b.mind.repair);
            !u.hidden && !repair && u.ratio >= bot.limits().0
        };
        let mut free: Vec<&Unit> = mine.iter().filter(fit).copied().collect();
        let noise: HashMap<u64, f64> = mine
            .iter()
            .map(|u| (u.uid, self.r.uniform(0.85, 1.2)))
            .collect();
        let flight =
            |u: &Unit, i: usize| u.at.distance(spot(front.points[i].at)) / u.speed.max(100.0);
        let cost = |u: &Unit, i: usize| {
            let mut k = if old.point_of(u.uid) == Some(i) {
                KEEP
            } else {
                1.0
            };
            if roles.get(&u.uid) == Some(&Role::Tank) && front.points[i].owner == c {
                k *= 0.8;
            }
            flight(u, i) * k * noise[&u.uid]
        };
        // equal tasks: no fixed order by the points' numbers
        let tie: Vec<f64> = front.points.iter().map(|_| self.r.random()).collect();
        jobs.sort_by(|a, b| {
            let by = b.weight.total_cmp(&a.weight);
            by.then(tie[a.point].total_cmp(&tie[b.point]))
        });
        for job in &mut jobs {
            if free.is_empty() {
                break;
            }
            let there = mine.iter().any(|u| old.point_of(u.uid) == Some(job.point));
            let dear = job.kind == Kind::Defend && st.held <= 1;
            let slack = i64::from(there) + i64::from(dear);
            if job.need > free.len() as i64 + slack && !bleeding {
                job.lost = true;
                continue;
            }
            free.sort_by(|a, b| cost(a, job.point).total_cmp(&cost(b, job.point)));
            for u in free.drain(..free.len().min(job.need as usize)) {
                out.tasks.insert(u.uid, (job.point, job.kind));
            }
        }
        if ahead && !free.is_empty() && !bleeding {
            // a reserve at the held point nearest the enemies
            let foes: Vec<&Unit> = units.iter().filter(|u| u.side != side).collect();
            let held = (0..front.points.len()).filter(|i| front.points[*i].owner == c);
            let near = super::mean(&foes)
                .and_then(|at| least(held, |i| spot(front.points[i].at).distance(at)));
            if let Some(i) = near {
                free.sort_by(|a, b| cost(a, i).total_cmp(&cost(b, i)));
                for u in free.drain(..free.len().min(2)) {
                    out.tasks.insert(u.uid, (i, Kind::Guard));
                }
            }
        }
        // the push: all those left attack one guarded point together, the leader's first
        let sent = |i: usize| mine.iter().any(|u| out.point_of(u.uid) == Some(i));
        let guarded: Vec<usize> = (0..front.points.len())
            .filter(|i| ![0, c].contains(&front.points[*i].owner) && !sent(*i))
            .collect();
        if !guarded.is_empty() && free.len() >= 2 {
            let n = free.len() as i64;
            let score = |i: usize| {
                let owner = Some(front.points[i].owner);
                let away = free.iter().map(|u| flight(u, i)).sum::<f64>() / n as f64;
                let weak = owner == st.last && st.last != st.lead;
                foes_near(i) as f64 + away / PUSH_TRAVEL - if owner == st.lead { 2.0 } else { 0.0 }
                    + if weak { 1.0 } else { 0.0 }
                    - bonus as f64
                    + 0.3 * tie[i]
            };
            let was = old.push.get(&side);
            let kept = was.filter(|w| {
                let on = now - w.since < PUSH_MIN_SEC;
                on && guarded.contains(&w.point) && foes_near(w.point) <= n + 2
            });
            let best = least(guarded.iter().copied(), score);
            let best = best.filter(|i| {
                let need = foes_near(*i) + 1 - bonus - i64::from(behind) + i64::from(ahead);
                n >= need || bleeding
            });
            if let Some(point) = kept.map(|w| w.point).or(best) {
                let at = spot(front.points[point].at);
                let home = b.spawn(side);
                let d = Some(home.distance(at)).filter(|d| *d != 0.0).unwrap_or(1.0);
                let k = (front.radius + PUSH_STAGE) / d;
                let rally = Pos::new(at.x + (home.x - at.x) * k, at.y + (home.y - at.y) * k);
                let ready = |u: &&&Unit| {
                    u.at.distance(rally) <= 900.0 || u.at.distance(at) <= front.radius + 300.0
                };
                let there = free.iter().filter(ready).count() as i64;
                let same = was.filter(|w| w.point == point);
                let since = same.map_or(now, |w| w.since);
                let most = (0.6 * n as f64).ceil() as i64;
                let enough = n.min(foes_near(point) + 1).min(most).max(2);
                let go =
                    same.is_some_and(|w| w.go) || there >= enough || now - since > PUSH_STAGE_SEC;
                let push = Push {
                    point,
                    since,
                    go,
                    rally,
                };
                out.push.insert(side, push);
                for u in free.drain(..) {
                    out.tasks.insert(u.uid, (point, Kind::Push));
                }
            }
        }
        // the rest strengthen the tasks they reach first
        let real = |j: &&Job| !j.lost && matches!(j.kind, Kind::Take | Kind::Defend);
        let mut rest: Vec<(f64, usize, Kind, i64)> = jobs
            .iter()
            .filter(real)
            .map(|j| (j.weight.min(3.0), j.point, j.kind, j.foes))
            .collect();
        if rest.is_empty() {
            let open = jobs.iter().filter(|j| !j.lost);
            rest = open
                .map(|j| (j.weight.min(3.0), j.point, j.kind, j.foes))
                .collect();
        }
        if rest.is_empty() {
            let all = 0..front.points.len();
            rest = all.map(|i| (1.0, i, Kind::Guard, 0)).collect();
        }
        let top = rest.iter().map(|r| r.0).fold(0.0, f64::max);
        for u in free {
            let far = |r: &&(f64, usize, Kind, i64)| cost(u, r.1) * (1.0 + 0.4 * r.3 as f64);
            let choice = rest.iter().filter(|r| r.0 >= top - 0.8);
            if let Some(r) = choice.min_by(|a, b| far(a).total_cmp(&far(b))) {
                out.tasks.insert(u.uid, (r.1, r.2));
            }
        }
        let main = jobs
            .iter()
            .max_by(|a, b| a.weight.total_cmp(&b.weight).then(b.point.cmp(&a.point)));
        if let Some(main) = main {
            for u in mine.iter().filter(|u| u.hidden) {
                let body = u.bot.and_then(|i| self.bots[i].body.as_ref());
                if !body.is_some_and(|b| b.mind.repair) {
                    out.tasks.insert(u.uid, (main.point, Kind::Hunt));
                }
            }
        }
    }

    // ------------------------------------------------------------ a pilot's part
    /// `sc_think`.
    pub(super) fn sector_control(
        &mut self,
        i: usize,
        body: &mut Body,
        v: &View,
        hero: i64,
        p: &Plan,
    ) {
        let now = v.now;
        let Some(b) = self.battles.get(&hero) else {
            return;
        };
        let Some(front) = b.front.clone() else {
            return;
        };
        let side = b.side(self.bots[i].company());
        let home = b.spawn(side);
        let (radius, attack_at, fell) = (b.radius, b.attack_at, b.fell.contains(&i));
        let reach = front.radius;
        let uid = self.bots[i].uid() as u64;
        let me = body.at;
        let points: Vec<Pos> = front.points.iter().map(|s| spot(s.at)).collect();
        if now < attack_at {
            body.target = None;
            let way = least(0..points.len(), |k| points[k].distance(home));
            let out = way.map(|k| (points[k], attack_at));
            return self.linger(i, body, v, p, home, radius * 0.8, out);
        }
        let d = self.bots[i].value();
        let speed = d.speed * body.pace;
        let ratio = (body.hp + body.shield) / (d.hp + d.shield).max(1.0);
        let at_home = me.distance(home) <= radius * 0.8;
        let patience = 0.6 + self.bots[i].trait_of("patience");
        if body.mind.regroup.is_none() {
            // back from its death it waits for others
            let wait = now + body.r.uniform(3.0, 10.0) * patience;
            body.mind.regroup = Some(if fell { wait } else { 0.0 });
        }
        let (low, aware) = self.bots[i].limits();
        if body.mind.repair || ratio < low && body.r.random() < aware {
            // the start area repairs the hull; the shield comes back on the way
            if body.hp >= REPAIRED * d.hp && (at_home || ratio >= REPAIRED) {
                body.mind.repair = false;
                body.mind.regroup = Some(now + body.r.uniform(1.0, 4.0) * patience);
            } else {
                body.mind.repair = true;
                body.target = self.mark(i, body, v, p, None, None, None);
                let healer = p.healer(uid, side, me).filter(|_| !at_home);
                let healer = healer.filter(|h| home.distance(me) > h.at.distance(me) + 1000.0);
                if let Some(h) = healer {
                    self.bots[i].tell_team("need_heal", now);
                    body.fly(v, h.at, 200.0);
                } else if !at_home {
                    let to = self.bots[i].spot("home", home, radius * 0.5);
                    body.travel(v, to, speed, 150.0);
                } else {
                    self.linger(i, body, v, p, home, radius * 0.7, None);
                }
                return;
            }
        }
        if at_home && body.mind.regroup.is_some_and(|t| now < t) {
            let ready = p.units.iter().filter(|u| {
                let bot = u.bot.and_then(|k| self.bots[k].body.as_ref());
                let whole = bot.is_some_and(|b| !b.mind.repair);
                u.side == side && u.uid != uid && whole && u.at.distance(home) <= radius
            });
            if ready.count() < REGROUP_MIN - 1 {
                body.target = self.mark(i, body, v, p, None, None, None);
                return self.linger(i, body, v, p, home, radius * 0.7, None);
            }
            self.bots[i].tell_team("regroup", now);
        }
        body.mind.regroup = Some(0.0);
        let order = p.sector.tasks.get(&uid).copied();
        let bot = &self.bots[i];
        let quick = 1.6 - bot.skill(Domain::Pvp);
        let (r, reaction) = (&mut body.r, bot.reaction());
        let delay = || reaction * r.uniform(0.4, 2.2) * quick;
        let task = body.mind.adopt(order, now, delay);
        let nearest = || least(0..points.len(), |k| points[k].distance(me));
        let Some((point, kind)) = task.or_else(|| nearest().map(|k| (k, Kind::Take))) else {
            return;
        };
        let at = points[point];
        let away = at.distance(me);
        let focus = p.sector.focus.get(&(side, point)).copied();
        let push = p.sector.push.get(&side);
        let push = push.filter(|u| kind == Kind::Push && u.point == point && !u.go);
        if let Some(u) = push.filter(|_| away > reach + 300.0) {
            body.target = self.mark(i, body, v, p, None, None, None);
            if u.rally.distance(me) > 500.0 {
                let to = self.bots[i].spot("rally", u.rally, 300.0);
                return body.travel(v, to, speed, 150.0);
            }
            return self.linger(i, body, v, p, u.rally, 450.0, None);
        }
        let own_spot = format!("('pt', {point})");
        if away > reach * 0.9 && kind != Kind::Hunt {
            // on the way it shoots what is in range, without a chase
            body.target = self.mark(i, body, v, p, None, None, None);
            if away > SPEED_FAR && (kind == Kind::Defend || focus.is_some()) {
                self.request(i, body, v, "speed", None);
            }
            let word = match kind {
                Kind::Take | Kind::Push => Some("push"),
                Kind::Defend => Some("defend"),
                _ => None,
            };
            if let Some(word) = word.filter(|_| away < reach * 3.0) {
                self.bots[i].tell_about(word, json!({"point": point + 1}), now);
            }
            let to = self.bots[i].spot(&own_spot, at, reach * 0.55);
            return body.travel(v, to, speed, 150.0);
        }
        self.at_point(i, body, v, p, (at, reach, kind), focus, &own_spot);
    }

    /// At its point: it fights there, helps, or holds it.
    #[allow(clippy::too_many_arguments)]
    fn at_point(
        &mut self,
        i: usize,
        body: &mut Body,
        v: &View,
        p: &Plan,
        (at, reach, kind): (Pos, f64, Kind),
        focus: Option<u64>,
        own_spot: &str,
    ) {
        let (now, me) = (v.now, body.at);
        let bot = &mut self.bots[i];
        let (bold, uid) = (bot.trait_of("aggression"), bot.uid() as u64);
        let speed = bot.value().speed * body.pace;
        let leash = if kind == Kind::Hunt {
            reach + 1500.0
        } else {
            let rash = 1.0 - bot.skill(Domain::Pvp);
            reach + 250.0 + CHASE_EXTRA * bold * rash * rash
        };
        let range = number(&self.pack.catalog.combat()["laser_range"]) + 250.0;
        let target = self.mark(i, body, v, p, Some(range), focus, Some((at, leash)));
        if target.is_some() && target != body.target && target == focus {
            self.request(i, body, v, "burst", target);
        }
        body.target = target;
        let hits = body.attackers.iter().filter(|a| now - a.1 < HIT_SEC);
        if hits.count() >= 2 {
            self.request(i, body, v, "defense", None);
        }
        let side = p.unit(uid).map(|u| u.side);
        if let Some(foe) = target.and_then(|t| p.unit(t)) {
            let ship = v.scene.ship(PlayerId(foe.uid));
            let pos = ship.map_or(foe.at, |s| s.at);
            let others = p.units.iter().filter(|u| Some(u.side) != side);
            if others.filter(|u| u.at.distance(me) < 600.0).count() >= 3 {
                self.request(i, body, v, "area", None);
            }
            if kind == Kind::Hunt {
                return self.approach(i, body, v, pos);
            }
            // at its distance, but in the circle: the capture needs it there
            let a = (me.y - pos.y).atan2(me.x - pos.x) + body.r.uniform(-0.4, 0.4);
            let want = 300.0 + 250.0 * (1.0 - bold);
            let keep = reach * 0.8 + if foe.ratio < 0.3 { FINISH * bold } else { 0.0 };
            let to = Pos::new(pos.x + a.cos() * want, pos.y + a.sin() * want);
            let to = clamp(to, at, keep);
            if to.distance(me) > 150.0 {
                body.fly(v, to, 150.0);
            }
            return;
        }
        if p.roles.get(&uid) == Some(&Role::Healer)
            && let Some((to, far)) = self.in_need(i, body, v)
        {
            if to.distance(me) > far * 0.8 {
                body.fly(v, clamp(to, at, reach * 0.9), 150.0);
            }
            return;
        }
        if kind == Kind::Hunt {
            let to = self.bots[i].spot(own_spot, at, reach);
            return body.travel(v, to, speed, 150.0);
        }
        self.linger(i, body, v, p, at, reach * 0.6, None);
    }
}

/// How a company stands at the moment of the plan.
struct Standing {
    late: bool,
    held: i64,
    /// The most points and tickets of another.
    top: i64,
    tickets: f64,
    most: f64,
    bonus: bool,
    lead: Option<i64>,
    last: Option<i64>,
}
