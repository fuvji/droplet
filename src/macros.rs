//! The macro modules, ported one-for-one from the AutoHotkey original.
//!
//! One input event runs on one short-lived worker. Every module bound to that
//! event runs its immediate sequence on that worker in `ACTION_ORDER`, so the
//! order is real instead of a race between threads. Hold continuations (stun
//! clicks, held repeat, release waits) follow on the same worker and keep the
//! module's busy gate. Waits are event driven where the key state matters and
//! QPC-precise where a fixed delay is needed.

#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;

use crate::config::Settings;
use crate::input::{self, Probe};
use crate::keys::{self, Btn, Ev, Key};
use crate::smart;

pub static CRYSTAL_BUSY: AtomicBool = AtomicBool::new(false);
static INV_BUSY: AtomicBool = AtomicBool::new(false);
static DASH_BUSY: AtomicBool = AtomicBool::new(false);
static ANCHOR_BUSY: AtomicBool = AtomicBool::new(false);
static WTAP_BUSY: AtomicBool = AtomicBool::new(false);
static SHIELD_BUSY: AtomicBool = AtomicBool::new(false);
static MACE_BUSY: AtomicBool = AtomicBool::new(false);
static BREACH_BUSY: AtomicBool = AtomicBool::new(false);
static POTION_BUSY: AtomicBool = AtomicBool::new(false);
static FASTUSE_BUSY: AtomicBool = AtomicBool::new(false);
static PEARL_BUSY: AtomicBool = AtomicBool::new(false);
static TOTEM_BUSY: AtomicBool = AtomicBool::new(false);
static AUTOUSE_BUSY: AtomicBool = AtomicBool::new(false);
/// QPC deadline for the next Sprint pulse. Zero means "pulse on the next tick".
static SPRINT_NEXT: AtomicI64 = AtomicI64::new(0);

/// Sprint keeps a 100 ms cadence while physical W is held. The watcher polls
/// faster than the deadline so timer granularity does not turn 100 ms into
/// 116 ms. The key itself is still a tap, never a held synthetic key.
pub const SPRINT_COOLDOWN_MS: i64 = 100;
pub const SPRINT_TICK_MS: u64 = 8;
pub const SPRINT_IDLE_MS: u64 = 100;

/// Poll fast only while the gate and sprint feature are armed. This keeps the
/// 100 ms pulse schedule from rounding up, while an unfocused or disabled
/// watcher wakes at the cooldown interval instead of 125 times per second.
#[inline]
pub fn sprint_wait_ms(armed: bool) -> u64 {
    if armed {
        SPRINT_TICK_MS
    } else {
        SPRINT_IDLE_MS
    }
}

// Toggle mode is a single latched worker per module, not a thread per press.
// A generation counter invalidates an old worker before a new latch can run,
// so rapid double-taps can never leave two loops injecting the same module.
const TOGGLE_SLOTS: usize = 11;
/// A Crystal press shorter than this is a tap, not a hold. The first place-
/// and-crystal sequence takes about 50 ms; the extra window keeps an ordinary
/// click from switching the hotbar back to the Return slot.
const CRYSTAL_HOLD_MS: i64 = 160;
static TOGGLE_ON: [AtomicBool; TOGGLE_SLOTS] = [const { AtomicBool::new(false) }; TOGGLE_SLOTS];
static TOGGLE_GEN: [AtomicU64; TOGGLE_SLOTS] = [const { AtomicU64::new(0) }; TOGGLE_SLOTS];
/// The generation of the Crystal toggle worker that should restore its Return
/// slot after the user switches the latch off. Tying it to a generation keeps
/// a quick off/on cycle from restoring in the middle of the next worker.
static CRYSTAL_RETURN_GEN: AtomicU64 = AtomicU64::new(0);

pub fn mode_module(mode_key: &str) -> &'static str {
    match mode_key {
        "vDMd" => "vD",
        "v1Md" => "v1",
        "v2Md" => "v2",
        "v3Md" => "v3",
        "v4Md" => "v4",
        "v5Md" => "v5",
        "v6Md" => "v6",
        "v7Md" => "v7",
        "v8Md" => "v8",
        "vABMd" => "vA",
        "vWMd" => "vW",
        _ => "",
    }
}

fn toggle_slot(module: &str) -> Option<usize> {
    match module {
        "vD" => Some(0),
        "v1" => Some(1),
        "v2" => Some(2),
        "v3" => Some(3),
        "v4" => Some(4),
        "v5" => Some(5),
        "v6" => Some(6),
        "v7" => Some(7),
        "v8" => Some(8),
        "vA" => Some(9),
        "vW" => Some(10),
        _ => None,
    }
}

pub fn toggle_active(module: &str) -> bool {
    toggle_slot(module)
        .map(|i| TOGGLE_ON[i].load(Ordering::Relaxed))
        .unwrap_or(false)
}

fn toggle_generation_is(module: &str, generation: u64) -> bool {
    toggle_slot(module)
        .map(|i| TOGGLE_GEN[i].load(Ordering::SeqCst) == generation)
        .unwrap_or(false)
}

fn request_crystal_toggle_return(generation: u64) {
    CRYSTAL_RETURN_GEN.store(generation, Ordering::SeqCst);
}

/// Consume the return request only for the worker that owned it. A new toggle
/// cycle gets a new generation, so it cannot accidentally perform the old
/// cycle's restore.
fn take_crystal_toggle_return(generation: u64) -> bool {
    generation != 0
        && CRYSTAL_RETURN_GEN
            .compare_exchange(generation, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
}

/// Consume and restore only while holding the same re-entrancy gate every
/// Crystal action uses. Taking the request before this gate lets a busy action
/// swallow it: the old code consumed the generation, failed to enter Busy, and
/// never put the Return slot back. Returning false here leaves the request in
/// place so the caller can retry once the action releases the gate.
fn try_restore_crystal_toggle_return<F: FnOnce()>(generation: u64, restore: F) -> bool {
    let Some(_busy) = Busy::enter(&CRYSTAL_BUSY) else {
        return false;
    };
    if take_crystal_toggle_return(generation) {
        restore();
        true
    } else {
        false
    }
}

/// Wait for the Crystal gate instead of dropping the request on the floor. A
/// newer off/on cycle clears the request, which ends this short-lived worker.
fn restore_crystal_toggle_return(generation: u64, s: &Settings) {
    while CRYSTAL_RETURN_GEN.load(Ordering::SeqCst) == generation {
        if try_restore_crystal_toggle_return(generation, || crystal_restore(s)) {
            return;
        }
        input::sleep_ms(2.0);
    }
}

fn repaint() {
    let hwnd = crate::app::main_hwnd();
    if hwnd != 0 {
        unsafe { crate::win::PostMessageW(hwnd, crate::win::WM_APP_TICK, 0, 0) };
    }
}

fn start_toggle(module: &'static str) -> Option<u64> {
    let slot = toggle_slot(module)?;
    let generation = TOGGLE_GEN[slot]
        .fetch_add(1, Ordering::SeqCst)
        .wrapping_add(1);
    if TOGGLE_ON[slot].swap(true, Ordering::SeqCst) {
        TOGGLE_ON[slot].store(false, Ordering::SeqCst);
        if module == "v5" {
            request_crystal_toggle_return(generation.wrapping_sub(1));
        }
        repaint();
        None
    } else {
        // Starting a fresh Crystal cycle invalidates any delayed restore from
        // the previous cycle. Without this, a restore worker that was waiting
        // for Busy could put the Return slot back in the middle of the new
        // Obsidian/Crystal sequence.
        if module == "v5" {
            CRYSTAL_RETURN_GEN.store(0, Ordering::SeqCst);
        }
        repaint();
        Some(generation)
    }
}

pub fn stop_toggle(module: &str) {
    if let Some(slot) = toggle_slot(module) {
        if !TOGGLE_ON[slot].load(Ordering::Relaxed) {
            return;
        }
        TOGGLE_GEN[slot].fetch_add(1, Ordering::SeqCst);
        TOGGLE_ON[slot].store(false, Ordering::SeqCst);
        repaint();
    }
}

/// Called from the focus watcher and from every master/module/reset change.
/// The early return keeps those settings paths from posting a repaint when no
/// latch is live, which is the normal case.
pub fn stop_all_toggles() {
    if !TOGGLE_ON.iter().any(|s| s.load(Ordering::Relaxed)) {
        return;
    }
    for slot in 0..TOGGLE_SLOTS {
        TOGGLE_GEN[slot].fetch_add(1, Ordering::SeqCst);
        TOGGLE_ON[slot].store(false, Ordering::SeqCst);
    }
    repaint();
}

/// RAII re-entrancy gate for one-shot macros. Holding the guard for the whole
/// sequence stops repeated input events from interleaving hotbar swaps, and
/// releasing it on every return/early-exit keeps a bad binding from wedging a
/// module until restart.
struct Busy(&'static AtomicBool);

impl Busy {
    fn enter(flag: &'static AtomicBool) -> Option<Busy> {
        if flag.swap(true, Ordering::SeqCst) {
            None
        } else {
            Some(Busy(flag))
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Keeps physical W auto-repeat out of the game while a W-Tap has synthetically
/// released forward. Dropped on every exit path so normal W input is untouched
/// outside the short tap window.
struct WRepeatGuard;

impl WRepeatGuard {
    fn on() -> WRepeatGuard {
        input::set_w_repeat_suppressed(true);
        WRepeatGuard
    }
}

impl Drop for WRepeatGuard {
    fn drop(&mut self) {
        input::set_w_repeat_suppressed(false);
    }
}

/// Number of macro activations since launch (shown in the panel).
pub static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// A Hold-mode module's immediate sequence. It hands back the part that has to
/// wait on the trigger, so the event worker can run the other owners first.
type Body = fn(&Settings, Ev, bool) -> Option<Tail>;

/// One worker for the whole event, not one per owner. Three owners used to mean
/// three threads starting at once, so the fixed order only decided who started
/// first. This worker runs the owners one after another in `ACTION_ORDER`.
fn spawn_event(s: Arc<Settings>, ev: Ev, set: ActionSet) {
    let _ = std::thread::Builder::new()
        .stack_size(96 * 1024)
        .spawn(move || run_event(ev, &s, set));
}

fn tap(binding: &str) {
    if let Some(k) = keys::parse(binding) {
        input::taps(&[k]);
    }
}

fn taps(bindings: &[&str]) {
    // Every caller passes one to three bindings, so the hot path keeps the
    // parsed keys on the stack instead of allocating a Vec for every tap.
    let mut ks = [Key::NONE; 4];
    let mut n = 0;
    for b in bindings {
        if let Some(k) = keys::parse(b) {
            if n < ks.len() {
                ks[n] = k;
                n += 1;
            }
        }
    }
    input::taps(&ks[..n]);
}

fn tap_key(k: Option<Key>) {
    if let Some(k) = k {
        input::taps(&[k]);
    }
}

fn lc(s: &Settings) {
    input::jitter(s.ghost, s.ghost_off);
    input::click2(Btn::Left);
}

fn rc(s: &Settings) {
    input::jitter(s.ghost, s.ghost_off);
    input::click2(Btn::Right);
}

/// The AHK `RC()` shape: jitter, then right-down and right-up as separate
/// SendInput calls instead of one batch.
fn rc_exact(s: &Settings) {
    input::jitter(s.ghost, s.ghost_off);
    input::click_exact(Btn::Right);
}

fn wait_smart(s: &Settings, module: &str, min: i32, max: i32) {
    smart::wait(s.smart, module, min, max);
}

/// Hydrogen's configurable Anchor wait, exposed as Min 47-97 and Max 53-103.
/// Smart timing may bias the value inside the selected envelope but never
/// moves the user's bounds. The pair is sorted before it is used.
fn anchor_wait_ms(s: &Settings) -> i32 {
    smart::pick(s.smart, "v6", s.anchor_min, s.anchor_max)
}

fn anchor_wait(s: &Settings) {
    input::sleep_ms(anchor_wait_ms(s) as f64);
}

/// Hydrogen's two fixed Anchor settles are 37-43 ms. They are deliberately
/// not exposed as sliders: only the final settle uses the configured range.
fn anchor_fixed_wait() {
    input::wait_range(37, 43);
}

fn tap_exact_key(k: Option<Key>) {
    if let Some(k) = k {
        input::tap_exact(k);
    }
}

#[cfg(test)]
fn hit(binding: &str, ev: Ev) -> bool {
    keys::ev(binding).map(|e| e == ev).unwrap_or(false)
}

/// Start one module for one event. In Hold mode the caller's event worker runs
/// the immediate sequence in dispatch order and may receive a `Tail` for the
/// part that continues while the trigger is held. Toggle mode still latches one
/// cadence worker per module, because a repeating module cannot share the
/// one-shot worker; stop_toggle/stop_all_toggles invalidate it before settings,
/// focus, or the master switch can leave it running. The latch flag is passed
/// to the body so hold-gated modules (Fast Use, Potion, Pearl, Shield, Crystal)
/// repeat instead of idling on a key that is already up by the time the worker
/// starts.
fn fire(
    s: &Arc<Settings>,
    ev: Ev,
    mode_key: &'static str,
    module: &'static str,
    body: Body,
) -> Option<Tail> {
    smart::on_trigger(module);
    if s.mode_is_toggle(mode_key) {
        if !s.master || !s.bool_at(module) {
            return None;
        }
        let Some(generation) = start_toggle(module) else {
            return None;
        };
        let s = s.clone();
        let _ = std::thread::Builder::new()
            .stack_size(96 * 1024)
            .spawn(move || {
                if s.low_latency {
                    input::boost_thread();
                }
                let mut ran = false;
                loop {
                    if !toggle_generation_is(module, generation) || !toggle_active(module) {
                        break;
                    }
                    RUNS.fetch_add(1, Ordering::Relaxed);
                    let _ = body(&s, ev, true);
                    ran = true;
                    if !toggle_generation_is(module, generation) || !toggle_active(module) {
                        break;
                    }
                    input::sleep_ms(55.0);
                }
                // A tap that never ran the module must not inject a hotbar
                // selection. A cycle that did work restores only once, after
                // the worker has stopped touching the hotbar.
                if ran && module == "v5" {
                    restore_crystal_toggle_return(generation, &s);
                }
            });
        return None;
    }
    RUNS.fetch_add(1, Ordering::Relaxed);
    body(s, ev, false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Dash,
    Shield,
    Mace,
    Breach,
    Potion,
    Crystal,
    Anchor,
    FastUse,
    Pearl,
    Totem,
    AutoUse,
    WTap,
    HoverInv,
}

/// One bit per action. A single input event can own several actions, so one
/// key can drive more than one module (for example Shield and Mace on X).
impl Action {
    #[inline]
    const fn bit(self) -> u16 {
        1u16 << (self as u16)
    }
}

/// Dispatch order on the event's single worker. Independent of binding order,
/// config order, and which chip was edited last, so two modules sharing a key
/// always run the same way.
const ACTION_ORDER: [Action; 13] = [
    Action::Shield,
    Action::Mace,
    Action::Breach,
    Action::Dash,
    Action::Potion,
    Action::Crystal,
    Action::Anchor,
    Action::FastUse,
    Action::Pearl,
    Action::Totem,
    Action::AutoUse,
    Action::WTap,
    Action::HoverInv,
];

/// Every module one input event routes to. A bitmask keeps the hook path to one
/// indexed read and one `&`: no list, no allocation, and no per-event scan when
/// a key is shared.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActionSet(u16);

impl ActionSet {
    pub const NONE: ActionSet = ActionSet(0);

    #[inline]
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub fn contains(self, action: Action) -> bool {
        self.0 & action.bit() != 0
    }

    #[inline]
    pub fn with(self, action: Action) -> ActionSet {
        ActionSet(self.0 | action.bit())
    }

    /// The owners of one event, in `ACTION_ORDER`.
    pub fn actions(self) -> impl Iterator<Item = Action> {
        ACTION_ORDER.into_iter().filter(move |a| self.contains(*a))
    }
}

/// Pre-parsed event-to-action table. The old hook path scanned up to 26
/// binding strings and their hash cache on every event; this table reduces that
/// hot path to one indexed read. Rebuild it whenever settings change.
pub struct TriggerMap {
    keys: [ActionSet; 256],
    mouse: [ActionSet; 8],
}

impl Default for TriggerMap {
    fn default() -> Self {
        TriggerMap {
            keys: [ActionSet::NONE; 256],
            mouse: [ActionSet::NONE; 8],
        }
    }
}

impl TriggerMap {
    pub fn build(s: &Settings) -> TriggerMap {
        let mut map = TriggerMap::default();
        map.bind(&s.dash_key, Action::Dash);
        map.bind(&s.dash_key2, Action::Dash);
        map.bind(&s.shield_key, Action::Shield);
        map.bind(&s.shield_key2, Action::Shield);
        map.bind(&s.mace_key, Action::Mace);
        map.bind(&s.mace_key2, Action::Mace);
        map.bind(&s.breach_key, Action::Breach);
        map.bind(&s.breach_key2, Action::Breach);
        map.bind(&s.potion_key, Action::Potion);
        map.bind(&s.potion_key2, Action::Potion);
        map.bind(&s.crystal_key, Action::Crystal);
        map.bind(&s.crystal_key2, Action::Crystal);
        map.bind(&s.anchor_key, Action::Anchor);
        map.bind(&s.anchor_key2, Action::Anchor);
        map.bind(&s.fastuse_key, Action::FastUse);
        map.bind(&s.fastuse_key2, Action::FastUse);
        map.bind(&s.pearl_key, Action::Pearl);
        map.bind(&s.pearl_key2, Action::Pearl);
        map.bind(&s.totem_key, Action::Totem);
        map.bind(&s.totem_key2, Action::Totem);
        map.bind(&s.autouse_key, Action::AutoUse);
        map.bind(&s.autouse_key2, Action::AutoUse);
        map.bind(&s.wtap_key, Action::WTap);
        map.bind(&s.hover_inv_key, Action::HoverInv);
        map
    }

    fn bind(&mut self, binding: &str, action: Action) {
        let Some(ev) = keys::ev(binding) else {
            return;
        };
        // Bindings accumulate. Two modules may deliberately share one key, and
        // a module's own second binding may repeat its first; both are OR-ed
        // into the same slot instead of the later one replacing the earlier.
        match ev {
            Ev::K(vk) if (vk as usize) < self.keys.len() => {
                self.keys[vk as usize] = self.keys[vk as usize].with(action);
            }
            Ev::M(btn) if (btn as usize) < self.mouse.len() => {
                self.mouse[btn as usize] = self.mouse[btn as usize].with(action);
            }
            _ => {}
        }
    }

    /// Every module bound to this event. Empty for an unbound event.
    #[inline]
    pub fn get(&self, ev: Ev) -> ActionSet {
        match ev {
            Ev::K(vk) if (vk as usize) < self.keys.len() => self.keys[vk as usize],
            Ev::M(btn) if (btn as usize) < self.mouse.len() => self.mouse[btn as usize],
            _ => ActionSet::NONE,
        }
    }
}

/// The deferred part of a Hold-mode owner: work that continues while the
/// trigger stays down. Every variant that owns a `Busy` keeps its module gated
/// from the immediate sequence through the continuation, exactly like the old
/// per-owner thread did, so auto-repeat cannot re-enter a held module.
/// Continuations run after every immediate sequence, in `ACTION_ORDER`.
enum Tail {
    /// Shield's stun click loop while the trigger stays down.
    Shield { ev: Ev, gate: Busy },
    /// Potion and Pearl hold their gate until release.
    Release { ev: Ev, gate: Busy },
    /// Crystal's hold loop and its one-time Return restore.
    Crystal { ev: Ev, started: i64, gate: Busy },
    /// Anchor's Air loop.
    Anchor { ev: Ev, keys: [Key; 3], gate: Busy },
    /// Fast Use's held right-click cadence.
    FastUse { ev: Ev, gate: Busy },
}

impl Tail {
    /// Potion and Pearl do nothing but hold their gate until the trigger is up.
    /// Running those waits after the active hold loops keeps a held Crystal,
    /// Anchor, or Fast Use from finding the key already released because
    /// another module's wait came first.
    fn holds_for_release(&self) -> bool {
        matches!(self, Tail::Release { .. })
    }

    fn run(self, s: &Settings) {
        match self {
            Tail::Shield { ev, gate: _gate } => {
                if !input::wait_up(ev, 60) && s.stun {
                    while input::raw_down(ev) {
                        lc(s);
                        wait_smart(s, "v1", 37, 43);
                    }
                }
            }
            Tail::Release { ev, gate: _gate } => {
                input::wait_up(ev, 60_000);
            }
            Tail::Crystal {
                ev,
                started,
                gate: _gate,
            } => {
                let mut repeated = false;
                while input::raw_down(ev) {
                    repeated = true;
                    wait_smart(s, "v5", s.crystal_min, s.crystal_max);
                    if !input::raw_down(ev) {
                        break;
                    }
                    rc(s);
                    wait_smart(s, "v5", s.crystal_min, s.crystal_max);
                    if !input::raw_down(ev) {
                        break;
                    }
                    lc(s);
                }
                let held_ms = elapsed_ms(started, input::now(), input::qpf());
                if crystal_hold_ready(repeated, held_ms) {
                    crystal_restore(s);
                }
            }
            Tail::Anchor {
                ev,
                keys,
                gate: _gate,
            } => {
                while input::raw_down(ev) {
                    normal_anchor(s, keys[0], keys[1], keys[2]);
                }
            }
            Tail::FastUse { ev, gate: _gate } => {
                while input::raw_down(ev) {
                    wait_smart(s, "vA", s.fastuse_min, s.fastuse_max);
                    if !input::raw_down(ev) {
                        break;
                    }
                    rc(s);
                }
            }
        }
    }
}

/// Route a raw input event to one worker, which runs every module bound to it
/// in `ACTION_ORDER`. The input hook never waits for a macro.
pub fn trigger(ev: Ev, s: &Arc<Settings>, map: &TriggerMap) {
    let set = map.get(ev);
    if set.is_empty() {
        return;
    }
    #[cfg(test)]
    EVENT_WORKERS.fetch_add(1, Ordering::Relaxed);
    spawn_event(s.clone(), ev, set);
}

/// Number of action slots a single event worker can carry.
const ACTION_COUNT: usize = ACTION_ORDER.len();

/// Test-only count of dispatch workers, so a test can prove one event costs
/// one thread instead of one per owner. The release build has no counter.
#[cfg(test)]
static EVENT_WORKERS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The whole event on one thread: every immediate sequence in `ACTION_ORDER`,
/// then every hold continuation. Active tails run in the same order; the two
/// gate-only release waits run last so they cannot consume a hold that a
/// Crystal, Anchor, or Fast Use loop still needs. A continuation owns its
/// module's busy gate from the sequence onward, so the ordered dispatch never
/// drops the gate between the click and the held tail.
fn run_event(ev: Ev, s: &Arc<Settings>, set: ActionSet) {
    if s.low_latency {
        input::boost_thread();
    }
    let mut tails: [Option<Tail>; ACTION_COUNT] = std::array::from_fn(|_| None);
    let mut count = 0;
    for action in set.actions() {
        if let Some(tail) = fire_action(action, ev, s) {
            if count < tails.len() {
                tails[count] = Some(tail);
                count += 1;
            }
        }
    }
    partition_active_tails(&mut tails, count);
    for slot in tails.iter_mut().take(count) {
        if let Some(tail) = slot.take() {
            tail.run(s);
        }
    }
}

/// Stable partition of the deferred tails: active hold loops first, in
/// dispatch order, then the gate-only release waits. Returns the number of
/// active tails. Potion and Pearl only wait for release, so running them last
/// keeps a held Crystal, Anchor, or Fast Use from finding the key already up.
fn partition_active_tails(tails: &mut [Option<Tail>], count: usize) -> usize {
    let mut active = 0;
    for i in 0..count {
        if tails[i]
            .as_ref()
            .is_some_and(|tail| !tail.holds_for_release())
        {
            tails.swap(active, i);
            active += 1;
        }
    }
    active
}

fn fire_action(action: Action, ev: Ev, s: &Arc<Settings>) -> Option<Tail> {
    match action {
        Action::Dash => fire(s, ev, "vDMd", "vD", dash),
        Action::Shield => fire(s, ev, "v1Md", "v1", shield),
        Action::Mace => fire(s, ev, "v2Md", "v2", mace_swap),
        Action::Breach => fire(s, ev, "v3Md", "v3", breach),
        Action::Potion => fire(s, ev, "v4Md", "v4", potion),
        Action::Crystal => fire(s, ev, "v5Md", "v5", crystal),
        Action::Anchor => fire(s, ev, "v6Md", "v6", anchor),
        Action::FastUse => fire(s, ev, "vABMd", "vA", fast_use),
        Action::Pearl => fire(s, ev, "v7Md", "v7", pearl),
        Action::Totem => fire(s, ev, "v8Md", "v8", totem_swap),
        Action::AutoUse => fire(s, ev, "vWMd", "vW", auto_use),
        Action::WTap => {
            // Most clicks are ordinary attacks. Only start W-Tap work when
            // forward is actually held.
            if s.wtap && input::physical_down(Ev::K(0x57)) {
                smart::on_trigger("wtap");
                RUNS.fetch_add(1, Ordering::Relaxed);
                w_tap(s, ev, false)
            } else {
                None
            }
        }
        Action::HoverInv => {
            RUNS.fetch_add(1, Ordering::Relaxed);
            inventory_peek(s, ev, false)
        }
    }
}

#[cfg(test)]
fn scan_action(s: &Settings, ev: Ev) -> ActionSet {
    // The reference implementation the index must agree with: ask every
    // binding, accumulate the hits, dedupe through the same bitmask.
    let mut set = ActionSet::NONE;
    if hit(&s.hover_inv_key, ev) {
        set = set.with(Action::HoverInv);
    }
    if hit(&s.wtap_key, ev) {
        set = set.with(Action::WTap);
    }
    if hit(&s.autouse_key, ev) || hit(&s.autouse_key2, ev) {
        set = set.with(Action::AutoUse);
    }
    if hit(&s.totem_key, ev) || hit(&s.totem_key2, ev) {
        set = set.with(Action::Totem);
    }
    if hit(&s.pearl_key, ev) || hit(&s.pearl_key2, ev) {
        set = set.with(Action::Pearl);
    }
    if hit(&s.fastuse_key, ev) || hit(&s.fastuse_key2, ev) {
        set = set.with(Action::FastUse);
    }
    if hit(&s.anchor_key, ev) || hit(&s.anchor_key2, ev) {
        set = set.with(Action::Anchor);
    }
    if hit(&s.crystal_key, ev) || hit(&s.crystal_key2, ev) {
        set = set.with(Action::Crystal);
    }
    if hit(&s.potion_key, ev) || hit(&s.potion_key2, ev) {
        set = set.with(Action::Potion);
    }
    if hit(&s.breach_key, ev) || hit(&s.breach_key2, ev) {
        set = set.with(Action::Breach);
    }
    if hit(&s.mace_key, ev) || hit(&s.mace_key2, ev) {
        set = set.with(Action::Mace);
    }
    if hit(&s.shield_key, ev) || hit(&s.shield_key2, ev) {
        set = set.with(Action::Shield);
    }
    if hit(&s.dash_key, ev) || hit(&s.dash_key2, ev) {
        set = set.with(Action::Dash);
    }
    set
}

// ------------------------------------------------------------------- macros

fn dash(s: &Settings, _ev: Ev, _latched: bool) -> Option<Tail> {
    if !s.master || !s.dash {
        return None;
    }
    // One Dash at a time. The cooldown begins after the Restore inputs, so
    // a second trigger cannot restart the sequence before the hotbar is back.
    let _busy = Busy::enter(&DASH_BUSY)?;
    // Spear select and attack share one SendInput batch so the client sees
    // them in the same input frame. Restore follows immediately, not a tick
    // later. The final sleep is the module cooldown, not input latency.
    input::jitter(s.ghost, s.ghost_off);
    input::tap_click(keys::parse(&s.dash_spear), Btn::Left);
    taps(&[&s.dash_restore, &s.dash_restore]);
    input::sleep_ms(s.dash_cd_ms() as f64);
    None
}

fn shield(s: &Settings, ev: Ev, latched: bool) -> Option<Tail> {
    if !s.master || !s.shield {
        return None;
    }
    let gate = Busy::enter(&SHIELD_BUSY)?;
    // Axe select and hit are one batch. The held tail still repeats the
    // ordinary click path so a physical hold keeps breaking the shield.
    input::jitter(s.ghost, s.ghost_off);
    input::tap_click(keys::parse(&s.shield_axe), Btn::Left);
    // Held past the tap window: keep breaking the shield until release. A
    // latched Toggle worker already repeats the tap, so the hold tail is only
    // for a physically held trigger. The wait belongs to the tail phase so it
    // cannot hold up the other owners of this event.
    if !latched && s.stun {
        Some(Tail::Shield { ev, gate })
    } else {
        None
    }
}

fn mace_swap(s: &Settings, _ev: Ev, _latched: bool) -> Option<Tail> {
    if !s.master || !s.mace {
        return None;
    }
    let _busy = Busy::enter(&MACE_BUSY)?;
    // Lead the click by the configured one-tick, two-tick or three-tick delay.
    // This gives the client time to settle the current hotbar action before the
    // mace swap, instead of clipping both inputs into the same frame.
    input::sleep_ms(s.mace_delay_ms() as f64);
    lc(s);
    tap(&s.mace_slot);
    None
}

fn breach(s: &Settings, _ev: Ev, _latched: bool) -> Option<Tail> {
    if !s.master || !s.breach {
        return None;
    }
    let _busy = Busy::enter(&BREACH_BUSY)?;
    lc(s);
    taps(&[&s.breach_mace, &s.breach_restore, &s.breach_restore]);
    None
}

fn potion(s: &Settings, ev: Ev, latched: bool) -> Option<Tail> {
    if !s.master || !s.potion {
        return None;
    }
    let gate = Busy::enter(&POTION_BUSY)?;
    if !latched && input::wait_up(ev, 100) {
        return None;
    }
    tap(&s.potion_slot1);
    rc(s);
    wait_smart(s, "v4", 37, 43);
    rc(s);
    tap(&s.potion_slot2);
    wait_smart(s, "v4", 37, 43);
    taps(&[&s.potion_restore, &s.potion_restore]);
    wait_smart(s, "v4", 37, 43);
    rc(s);
    if latched {
        None
    } else {
        Some(Tail::Release { ev, gate })
    }
}

fn crystal_restore(s: &Settings) {
    taps(&[&s.crystal_restore, &s.crystal_restore]);
}

/// Only a press that survives the hold window and actually reaches the repeat
/// loop restores the Return slot. A quick tap never qualifies.
fn crystal_hold_ready(repeated: bool, elapsed_ms: i64) -> bool {
    repeated && elapsed_ms >= CRYSTAL_HOLD_MS
}

/// Convert a QPC interval to whole milliseconds without overflowing on a long
/// hold. The same helper feeds the policy test, so the threshold is tested in
/// the units the macro actually sees.
fn elapsed_ms(start: i64, end: i64, qpf: i64) -> i64 {
    end.saturating_sub(start).saturating_mul(1000) / qpf.max(1)
}

fn crystal(s: &Settings, ev: Ev, latched: bool) -> Option<Tail> {
    if !s.master || !s.crystal {
        return None;
    }
    let obs = keys::parse(&s.crystal_obsidian);
    let cry = keys::parse(&s.crystal_slot);
    let (Some(obs), Some(cry)) = (obs, cry) else {
        return None;
    };
    if obs == cry {
        return None;
    }
    let gate = Busy::enter(&CRYSTAL_BUSY)?;
    let started = input::now();
    tap_exact_key(Some(obs));
    rc(s);
    wait_smart(s, "v5", s.crystal_min, s.crystal_max);
    tap_exact_key(Some(cry));
    rc(s);

    // A latched worker repeats the whole place-and-crystal pair on its next
    // iteration, so the held-trigger tail is skipped to avoid double cadence.
    // A short tap releases during the sequence above and never enters the
    // loop, so it deliberately leaves the current hotbar slot alone. A real
    // hold enters the repeat loop and restores once it has lasted the hold
    // window and the trigger is released. The loop is deferred so a held
    // Crystal cannot starve the other owners of the same event.
    if latched {
        None
    } else {
        Some(Tail::Crystal { ev, started, gate })
    }
}

/// Anchor PvP, ported from Hydrogen's `A6` branch.
///
/// Literal order: select anchor, place, 37-43 ms, click again, select
/// glowstone, 37-43 ms, tap totem twice, configured wait, detonate. The
/// distinct-slot guard and busy guard are Droplet safety additions around the
/// same sequence. When AIR is on, holding the trigger repeats the entire
/// sequence after the final click, exactly like Hydrogen's `vE` loop.
fn anchor(s: &Settings, ev: Ev, latched: bool) -> Option<Tail> {
    if !s.master || !s.anchor {
        return None;
    }
    let gate = Busy::enter(&ANCHOR_BUSY)?;
    let anchor = keys::parse(&s.anchor_slot);
    let glow = keys::parse(&s.glowstone_slot);
    let totem = keys::parse(&s.anchor_totem);
    let (Some(anchor), Some(glow), Some(totem)) = (anchor, glow, totem) else {
        return None;
    };
    if !anchor_slots_ok(anchor, glow, totem) {
        return None;
    }

    normal_anchor(s, anchor, glow, totem);
    if latched || !s.anchor_air {
        None
    } else {
        Some(Tail::Anchor {
            ev,
            keys: [anchor, glow, totem],
            gate,
        })
    }
}

/// All three Anchor slots must be valid and distinct. Sharing a slot silently
/// turns the sequence into repeated uses of the same item.
fn anchor_slots_ok(anchor: Key, glow: Key, totem: Key) -> bool {
    anchor != glow && anchor != totem && glow != totem
}

/// Hydrogen A6, with no extra clicks or hidden sleeps. The two fixed settles
/// stay at the original 37-43 ms; the last settle is the user's Min/Max pair.
fn normal_anchor(s: &Settings, anchor: Key, glow: Key, totem: Key) {
    tap_exact_key(Some(anchor));
    rc_exact(s);
    anchor_fixed_wait();
    rc_exact(s);
    tap_exact_key(Some(glow));
    anchor_fixed_wait();
    tap_exact_key(Some(totem));
    tap_exact_key(Some(totem));
    anchor_wait(s);
    rc_exact(s);
}

fn fast_use(s: &Settings, ev: Ev, latched: bool) -> Option<Tail> {
    if !s.master || !s.fastuse {
        return None;
    }
    let gate = Busy::enter(&FASTUSE_BUSY)?;
    if latched {
        // The Toggle worker owns the cadence; one use per iteration.
        rc(s);
        return None;
    }
    if !input::raw_down(ev) {
        return None;
    }
    rc(s);
    Some(Tail::FastUse { ev, gate })
}

fn pearl(s: &Settings, ev: Ev, latched: bool) -> Option<Tail> {
    if !s.master || !s.pearl {
        return None;
    }
    let gate = Busy::enter(&PEARL_BUSY)?;
    // Pearl select and throw are one batch, so the throw cannot land on the
    // previously held slot. The catch sequence is unchanged.
    input::jitter(s.ghost, s.ghost_off);
    input::tap_click(keys::parse(&s.pearl_slot), Btn::Right);
    if latched || !input::wait_up(ev, 90) {
        tap(&s.pearl_catch);
        tap(&s.pearl_catch);
        if s.catch_w {
            rc(s);
        }
        if !latched {
            return Some(Tail::Release { ev, gate });
        }
    }
    None
}

fn totem_swap(s: &Settings, _ev: Ev, _latched: bool) -> Option<Tail> {
    if !s.master || !s.totem {
        return None;
    }
    let _busy = Busy::enter(&TOTEM_BUSY)?;
    tap(&s.totem_hotbar);
    wait_smart(s, "v8", 47, 53);
    tap(&s.totem_swap);
    None
}

fn auto_use(s: &Settings, _ev: Ev, _latched: bool) -> Option<Tail> {
    if !s.master || !s.auto_use {
        return None;
    }
    let _busy = Busy::enter(&AUTOUSE_BUSY)?;
    tap(&s.autouse_slot);
    rc(s);
    wait_smart(s, "vW", 10, 20);
    tap(&s.mace_slot);
    None
}

fn inventory_peek(s: &Settings, _ev: Ev, _latched: bool) -> Option<Tail> {
    if !s.master || !s.totem || !s.hover_inv {
        return None;
    }
    let _busy = Busy::enter(&INV_BUSY)?;
    tap(&s.totem_hotbar);
    None
}

fn wtap_hold_ms(s: &Settings) -> i32 {
    // Select one value for the whole tap. The selected slider envelope is the
    // time the relevant key is actually held/released.
    smart::pick(s.smart, "wtap", s.wtap_min, s.wtap_max).max(input::TICK_MS)
}

fn wtap_uses_s(s: &Settings) -> bool {
    s.wtap_mode.eq_ignore_ascii_case("S")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WtapPlan {
    release_forward: bool,
    tap_back: bool,
    hold_ms: i32,
}

fn wtap_plan(s: &Settings) -> WtapPlan {
    WtapPlan {
        // Both modes release W. Holding W and S together cancels movement in
        // Minecraft, so S-tap must let go of forward to actually step back.
        release_forward: true,
        tap_back: wtap_uses_s(s),
        hold_ms: wtap_hold_ms(s),
    }
}

fn w_tap(s: &Settings, _ev: Ev, _latched: bool) -> Option<Tail> {
    if !s.master || !s.wtap || CRYSTAL_BUSY.load(Ordering::Relaxed) {
        return None;
    }
    let w = Ev::K(0x57);
    if !input::physical_down(w) {
        return None;
    }
    let w_key = match keys::parse("w") {
        Some(k) => k,
        None => return None,
    };
    // A fast click can release the attack button before this short-lived
    // thread starts. The trigger event is the attack; do not re-check it.
    let _busy = Busy::enter(&WTAP_BUSY)?;

    let plan = wtap_plan(s);
    let s_ev = Ev::K(0x53);
    let s_key = if plan.tap_back {
        match keys::parse("s") {
            Some(k) => Some(k),
            None => return None,
        }
    } else {
        None
    };

    // Let go of forward in both modes. For S-tap, keeping W down would make the
    // game cancel W+S and produce no backward movement at all. Suppress held-W
    // auto-repeat until forward is restored below.
    let _suppress_w = if plan.release_forward {
        Some(WRepeatGuard::on())
    } else {
        None
    };
    if plan.release_forward {
        input::release(w_key);
    }

    let mut own_s = false;
    if let Some(k) = s_key {
        if !input::physical_down(s_ev) {
            input::press(k);
            own_s = true;
        }
    }

    input::sleep_ms(plan.hold_ms as f64);

    if own_s {
        if let Some(k) = s_key {
            if !input::physical_down(s_ev) {
                input::release(k);
            }
        }
    }

    // Restore forward only if the user is still physically holding it. If they
    // let go during the tap, leaving it released avoids a stuck key.
    if plan.release_forward && input::physical_down(w) {
        input::press(w_key);
    }
    None
}

// ------------------------------------------------------------------- watchers

#[inline]
pub fn sprint_reset() {
    SPRINT_NEXT.store(0, Ordering::Relaxed);
}

#[inline]
fn sprint_due(next: i64, now: i64) -> bool {
    next == 0 || now >= next
}

/// True when the next sprint pulse is due. The watcher checks this before
/// cloning the settings snapshot, so most 8 ms polls do no binding work.
#[inline]
pub fn sprint_due_now() -> bool {
    sprint_due(SPRINT_NEXT.load(Ordering::Relaxed), input::now())
}

#[inline]
fn sprint_deadline(now: i64, qpf: i64) -> i64 {
    let cooldown = qpf.saturating_mul(SPRINT_COOLDOWN_MS) / 1000;
    now.saturating_add(cooldown.max(1))
}

/// Watches physical W, never Droplet's injected W events. Sprint is the one
/// repeating watcher in Droplet: while W is genuinely held it taps the sprint
/// binding every 100 ms. The key is never held down between pulses, and the
/// 8 ms watcher does no binding work until a pulse is actually due.
pub fn sprint_tick(s: &Settings) {
    let want = s.master && s.sprint && input::physical_down(Ev::K(0x57));
    if !want {
        sprint_reset();
        return;
    }

    let now = input::now();
    if !sprint_due(SPRINT_NEXT.load(Ordering::Relaxed), now) {
        return;
    }
    // Schedule before injecting so a slow SendInput call cannot double-pulse.
    SPRINT_NEXT.store(sprint_deadline(now, input::qpf()), Ordering::Relaxed);

    let Some(key) = keys::parse(&s.sprint_key) else {
        return;
    };
    // Never inject a pulse over the user's own held sprint key.
    if !input::physical_down(key.ev()) {
        input::taps(&[key]);
    }
}

/// Magenta crosshair detection. Sampling is separated from the settings read
/// so the watcher only clones settings when the pixel actually matches.
#[inline]
pub fn totem_flash(probe: &Probe) -> bool {
    let (r, g, b) = probe.sample_cursor();
    r > 214 && g < 41 && b > 214
}

pub fn totem_tap(s: &Settings) {
    if s.master && s.totem {
        tap(&s.totem_swap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // The Crystal return request is process-global. These tests exercise its
    // ordering directly, so serialize the tests that mutate it.
    static CRYSTAL_TEST_LOCK: Mutex<()> = Mutex::new(());

    // Dedicated gates for the tail-ordering test. Keeping them out of the
    // module gates means the test cannot block a real Crystal or Shield test.
    static TAIL_GATES: [AtomicBool; 3] = [const { AtomicBool::new(false) }; 3];

    #[test]
    fn wtap_modes_and_hold_delay_follow_the_slider() {
        let mut s = Settings::default();
        assert!(wtap_uses_s(&s));
        assert_eq!((s.wtap_min, s.wtap_max), (132, 148));
        assert!((132..=148).contains(&wtap_hold_ms(&s)));

        s.wtap_mode = "W".into();
        let w = wtap_plan(&s);
        assert!(!wtap_uses_s(&s));
        assert!(w.release_forward);
        assert!(!w.tap_back);
        assert!((132..=148).contains(&w.hold_ms), "hold={}", w.hold_ms);

        s.wtap_mode = "S".into();
        let tap = wtap_plan(&s);
        assert!(wtap_uses_s(&s));
        assert!(tap.release_forward);
        assert!(tap.tap_back);
        assert!((132..=148).contains(&tap.hold_ms), "hold={}", tap.hold_ms);
    }

    #[test]
    fn crystal_return_requires_a_hold_not_a_tap() {
        const QPF: i64 = 10_000_000;
        // Tap: released before the repeat loop; elapsed time alone never
        // restores. Short repeat-loop press: still below the threshold. Hold:
        // reaches the threshold. Long tap: still does not restore.
        assert!(!crystal_hold_ready(false, elapsed_ms(0, 500_000, QPF)));
        assert!(!crystal_hold_ready(true, elapsed_ms(0, 1_590_000, QPF)));
        assert!(crystal_hold_ready(true, elapsed_ms(0, 1_600_000, QPF)));
        assert!(!crystal_hold_ready(false, elapsed_ms(0, 5_000_000, QPF)));
        assert_eq!(elapsed_ms(0, 1_600_000, QPF), CRYSTAL_HOLD_MS);
    }

    #[test]
    fn crystal_toggle_off_requests_one_return() {
        let _guard = CRYSTAL_TEST_LOCK.lock().unwrap();
        stop_toggle("v5");
        CRYSTAL_RETURN_GEN.store(0, Ordering::SeqCst);
        let generation = start_toggle("v5").expect("the first Crystal press should latch");
        assert!(
            start_toggle("v5").is_none(),
            "the second press should unlatch"
        );
        assert!(take_crystal_toggle_return(generation));
        assert!(!take_crystal_toggle_return(generation));
        assert!(!take_crystal_toggle_return(generation.wrapping_add(1)));
    }

    #[test]
    fn busy_crystal_cannot_consume_the_return_request() {
        let _guard = CRYSTAL_TEST_LOCK.lock().unwrap();
        stop_toggle("v5");
        CRYSTAL_RETURN_GEN.store(0, Ordering::SeqCst);
        let generation = start_toggle("v5").expect("the first Crystal press should latch");
        assert!(
            start_toggle("v5").is_none(),
            "the second press should unlatch"
        );
        assert_eq!(CRYSTAL_RETURN_GEN.load(Ordering::SeqCst), generation);

        let busy = Busy::enter(&CRYSTAL_BUSY).expect("test should own the Crystal gate");
        let mut restored = false;
        assert!(!try_restore_crystal_toggle_return(generation, || {
            restored = true;
        }));
        assert!(!restored, "a busy action must not run the restore");
        assert_eq!(
            CRYSTAL_RETURN_GEN.load(Ordering::SeqCst),
            generation,
            "the pending request must remain after a failed Busy enter"
        );

        drop(busy);
        assert!(try_restore_crystal_toggle_return(generation, || {
            restored = true;
        }));
        assert!(restored);
        assert_eq!(CRYSTAL_RETURN_GEN.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn starting_a_new_crystal_cycle_cancels_a_stale_restore() {
        let _guard = CRYSTAL_TEST_LOCK.lock().unwrap();
        stop_toggle("v5");
        CRYSTAL_RETURN_GEN.store(0, Ordering::SeqCst);
        let generation = start_toggle("v5").expect("the first Crystal press should latch");
        assert!(
            start_toggle("v5").is_none(),
            "the second press should unlatch"
        );
        assert_eq!(CRYSTAL_RETURN_GEN.load(Ordering::SeqCst), generation);

        assert!(
            start_toggle("v5").is_some(),
            "the next press starts a new cycle"
        );
        assert_eq!(CRYSTAL_RETURN_GEN.load(Ordering::SeqCst), 0);
        stop_toggle("v5");
    }

    #[test]
    fn assigning_xbutton1_to_anchor_routes_it_to_anchor() {
        let mut s = Settings::default();
        s.set_binding("v6Bn", "XButton1");
        let map = TriggerMap::build(&s);
        assert!(map.get(Ev::M(Btn::X1)).contains(Action::Anchor));
    }

    #[test]
    fn one_key_runs_every_module_bound_to_it() {
        // The requested shape: Shield and Mace on the same key. Both are
        // owners of that event, and one worker runs them in order.
        let mut s = Settings::default();
        s.set_binding("v1Bn", "X");
        s.set_binding("v2Bn", "X");
        let map = TriggerMap::build(&s);
        let set = map.get(Ev::K(0x58));
        assert!(set.contains(Action::Shield));
        assert!(set.contains(Action::Mace));
        assert_eq!(set, scan_action(&s, Ev::K(0x58)));
        // X also ships as Anchor's trigger, so this is the real shape of the
        // request: one key driving three modules, in a fixed order.
        assert_eq!(
            set.actions().collect::<Vec<_>>(),
            vec![Action::Shield, Action::Mace, Action::Anchor],
            "dispatch order must not depend on binding order"
        );

        // A module's own second binding on the same key is one owner, not two.
        s.set_binding("v1B2", "X");
        let map = TriggerMap::build(&s);
        assert_eq!(map.get(Ev::K(0x58)).actions().count(), 3);

        // An unbound key still routes nowhere.
        assert!(map.get(Ev::K(0x99)).is_empty());
    }

    #[test]
    fn hold_tails_keep_order_and_release_waits_run_last() {
        // Potion (5th in ACTION_ORDER), Crystal (6th), and Anchor (7th) insert
        // their deferred work in that order. Potion's gate-only release wait
        // must not run before Crystal's and Anchor's active hold loops: doing
        // so would consume the hold and skip Crystal's Return restore.
        let mut tails: [Option<Tail>; ACTION_COUNT] = std::array::from_fn(|_| None);
        let ev = Ev::K(0x5A);
        tails[0] = Some(Tail::Release {
            ev,
            gate: Busy::enter(&TAIL_GATES[0]).expect("release gate"),
        });
        tails[1] = Some(Tail::Crystal {
            ev,
            started: 0,
            gate: Busy::enter(&TAIL_GATES[1]).expect("crystal gate"),
        });
        tails[2] = Some(Tail::Anchor {
            ev,
            keys: [
                keys::parse("1").unwrap(),
                keys::parse("2").unwrap(),
                keys::parse("3").unwrap(),
            ],
            gate: Busy::enter(&TAIL_GATES[2]).expect("anchor gate"),
        });

        assert_eq!(partition_active_tails(&mut tails, 3), 2);
        assert!(matches!(tails[0].as_ref(), Some(Tail::Crystal { .. })));
        assert!(matches!(tails[1].as_ref(), Some(Tail::Anchor { .. })));
        assert!(matches!(tails[2].as_ref(), Some(Tail::Release { .. })));
    }

    #[test]
    fn one_event_dispatches_one_worker_for_every_owner() {
        // Shield, Mace and Anchor on X used to start three threads at once, so
        // the fixed order only decided who started first. The event now uses
        // one worker, and that worker runs all three sequences in order.
        let mut s = Settings::default();
        s.master = false; // no module may inject while this test runs
        s.low_latency = false;
        s.set_binding("v1Bn", "X");
        s.set_binding("v2Bn", "X");
        let map = TriggerMap::build(&s);
        let set = map.get(Ev::K(0x58));
        assert_eq!(set.actions().count(), 3);
        assert_eq!(
            set.actions().collect::<Vec<_>>(),
            vec![Action::Shield, Action::Mace, Action::Anchor]
        );

        let s = Arc::new(s);
        let before = EVENT_WORKERS.load(Ordering::SeqCst);
        trigger(Ev::K(0x58), &s, &map);
        let after = EVENT_WORKERS.load(Ordering::SeqCst);
        assert_eq!(after - before, 1, "one worker per event, not one per owner");
    }

    #[test]
    fn shared_default_and_custom_binding_keep_both_owners() {
        // Breach ships on XButton1. Binding Anchor there as well must leave the
        // Breach owner in place instead of silently clearing it.
        let mut s = Settings::default();
        s.set_binding("v6Bn", "XButton1");
        let map = TriggerMap::build(&s);
        let set = map.get(Ev::M(Btn::X1));
        assert!(set.contains(Action::Breach));
        assert!(set.contains(Action::Anchor));
        assert_eq!(set, scan_action(&s, Ev::M(Btn::X1)));
    }

    #[test]
    fn sprint_waits_fast_only_while_armed() {
        assert_eq!(sprint_wait_ms(true), SPRINT_TICK_MS);
        assert_eq!(sprint_wait_ms(false), SPRINT_IDLE_MS);
        assert!(sprint_wait_ms(false) > sprint_wait_ms(true));
    }

    #[test]
    fn sprint_pulses_every_hundred_ms() {
        let qpf = 10_000_000i64;
        let first = 123_456i64;
        let deadline = sprint_deadline(first, qpf);
        assert_eq!(deadline - first, qpf / 10);
        assert!(!sprint_due(deadline, first));
        assert!(!sprint_due(deadline, deadline - 1));
        assert!(sprint_due(deadline, deadline));
        assert_eq!(sprint_deadline(deadline, qpf) - deadline, qpf / 10);
    }

    #[test]
    fn anchor_waits_follow_the_configured_range() {
        let mut s = Settings::default();
        for _ in 0..100 {
            let wait = anchor_wait_ms(&s);
            assert!((47..=53).contains(&wait), "wait={wait}");
        }

        s.anchor_min = 37;
        s.anchor_max = 43;
        for _ in 0..100 {
            let wait = anchor_wait_ms(&s);
            assert!((37..=43).contains(&wait), "wait={wait}");
        }

        s.anchor_min = 97;
        s.anchor_max = 65;
        for _ in 0..100 {
            let wait = anchor_wait_ms(&s);
            assert!((65..=97).contains(&wait), "wait={wait}");
        }
    }

    #[test]
    fn anchor_air_defaults_on_like_hydrogen() {
        let s = Settings::default();
        assert!(s.anchor_air);
    }

    #[test]
    fn anchor_slots_must_be_distinct() {
        let a = keys::parse("1").unwrap();
        let b = keys::parse("2").unwrap();
        let c = keys::parse("3").unwrap();
        assert!(anchor_slots_ok(a, b, c));
        assert!(!anchor_slots_ok(a, a, c));
        assert!(!anchor_slots_ok(a, c, a));
        assert!(!anchor_slots_ok(c, b, b));
    }

    #[test]
    fn toggle_slots_cover_every_mode_key_once() {
        let mode_keys = [
            "vDMd", "v1Md", "v2Md", "v3Md", "v4Md", "v5Md", "v6Md", "v7Md", "v8Md", "vABMd", "vWMd",
        ];
        let mut slots = Vec::new();
        for key in mode_keys {
            let module = mode_module(key);
            assert!(!module.is_empty(), "no module for {key}");
            let slot = toggle_slot(module).expect("module has no toggle slot");
            assert!(!slots.contains(&slot), "slot {slot} is shared by {key}");
            slots.push(slot);
        }
        assert_eq!(slots.len(), TOGGLE_SLOTS);
    }

    #[test]
    fn toggle_latch_flips_and_invalidates_the_old_generation() {
        let module = "v1";
        stop_toggle(module);
        assert!(!toggle_active(module));

        let first = start_toggle(module).expect("first press latches");
        assert!(toggle_active(module));
        assert!(toggle_generation_is(module, first));

        // A second press must unlatch without starting a second worker.
        assert!(start_toggle(module).is_none());
        assert!(!toggle_active(module));
        assert!(!toggle_generation_is(module, first));

        // stop_toggle is idempotent for an already latched-off module.
        stop_toggle(module);
        assert!(!toggle_active(module));
    }

    #[test]
    fn trigger_index_matches_the_binding_scan_and_is_faster() {
        use std::time::Instant;

        let s = Settings::default();
        let map = TriggerMap::build(&s);
        let events = [
            Ev::K(0x42),
            Ev::K(0x51),
            Ev::K(0x52),
            Ev::M(Btn::X1),
            Ev::K(0x43),
            Ev::K(0x5A),
            Ev::K(0x58),
            Ev::M(Btn::X2),
            Ev::M(Btn::Middle),
            Ev::K(0x4E),
            Ev::K(0x56),
            Ev::M(Btn::Left),
            Ev::K(0x45),
            Ev::K(0x99),
        ];
        for ev in events {
            assert_eq!(map.get(ev), scan_action(&s, ev), "event {ev:?}");
        }
        assert!(map.get(Ev::K(0x58)).contains(Action::Anchor));
        assert!(map.get(Ev::K(0x45)).contains(Action::HoverInv));
        assert!(map.get(Ev::K(0x99)).is_empty());

        let ev = Ev::K(0x58);
        let n = 1_000_000u32;
        for _ in 0..10_000 {
            std::hint::black_box(map.get(ev));
            std::hint::black_box(scan_action(&s, ev));
        }
        let start = Instant::now();
        for _ in 0..n {
            std::hint::black_box(map.get(ev));
        }
        let indexed = start.elapsed().as_nanos() as f64 / n as f64;

        let start = Instant::now();
        for _ in 0..n {
            std::hint::black_box(scan_action(&s, ev));
        }
        let scan = start.elapsed().as_nanos() as f64 / n as f64;
        println!(
            "trigger route: indexed={indexed:.2} ns  scan={scan:.2} ns  speedup={:.1}x",
            scan / indexed
        );
        assert!(indexed < scan, "indexed={indexed} ns scan={scan} ns");
    }
}
