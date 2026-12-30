//! The pointer to a managed object. Managed code runs one thread at a time (see threads.rs), so counting references and
//! locking an object need no atomic operations: the lock that passes the turn on orders the memory of the threads.
//!
//! Whoever clones, drops or locks one of these pointers must have the turn. Debug builds check that.
//!
//! Counting alone never frees objects that point to each other, such as a control and its children. `collect` finds
//! those groups: it counts the pointers that the tracked objects hold themselves. An object with more pointers than that
//! is in use from outside, and so is everything it leads to. The rest can only be reached from itself.
use std::cell::{Cell, UnsafeCell};
use std::convert::Infallible;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;

#[repr(C)]
struct Inner<T> {
    strong: Cell<u32>,
    /// Weak pointers, and one for all strong ones together
    weak: Cell<u32>,
    /// Place in the list of tracked objects, counted from 1. 0: not tracked
    slot: Cell<u32>,
    busy: Cell<bool>,
    value: UnsafeCell<ManuallyDrop<T>>,
}

pub struct Shared<T>(NonNull<Inner<T>>);
pub struct Weak<T>(NonNull<Inner<T>>);

/// What `collect` has to know about the values behind the pointers.
pub trait Object: Sized + 'static {
    /// Calls `f` once for every strong pointer that the value holds. Leaving one out only means that a group is kept.
    fn pointers(&self, _f: &mut dyn FnMut(&Shared<Self>)) {}
    /// What replaces the value of an object that nobody can reach
    fn nothing() -> Self;
    const TRACKED: bool = false;
}

/// The start of every block, whatever its value is.
type Head = NonNull<Inner<()>>;

/// All tracked objects. Only the thread with the turn uses the list; tests run in parallel, so each has its own.
struct Tracked { on: Cell<bool>, list: UnsafeCell<Vec<Head>> }
// SAFETY: see above.
unsafe impl Sync for Tracked {}

#[cfg(not(test))]
fn tracked() -> &'static Tracked {
    static T: Tracked = Tracked { on: Cell::new(false), list: UnsafeCell::new(Vec::new()) };
    &T
}
#[cfg(test)]
fn tracked() -> &'static Tracked {
    thread_local! { static T: &'static Tracked = Box::leak(Box::new(Tracked { on: Cell::new(false), list: UnsafeCell::new(Vec::new()) })); }
    T.with(|t| *t)
}

/// Objects that are made from now on take part in `collect`.
pub fn track() { tracked().on.set(true); }

/// The number of tracked objects
pub fn count() -> usize { unsafe { &*tracked().list.get() }.len() }

#[cold]
#[inline(never)]
fn forget(slot: u32) {
    // SAFETY: nobody else holds a reference into the list. The last object moves to the free place.
    let list = unsafe { &mut *tracked().list.get() };
    let at = slot as usize - 1;
    list.swap_remove(at);
    if let Some(moved) = list.get(at) { unsafe { moved.as_ref() }.slot.set(slot); }
}

/// Frees the objects of type `T`, the only tracked one, that are only reachable from each other. Returns how many.
pub fn collect<T: Object>() -> usize {
    check();
    // SAFETY: all blocks in the list are alive and hold a `T`. Nothing here makes or frees an object before the end.
    let at = |i: usize| -> &'static Inner<T> { unsafe { (&(*tracked().list.get()))[i].cast::<Inner<T>>().as_ref() } };
    let n = count();
    let each = |i: usize, f: &mut dyn FnMut(usize)| {
        // Whoever holds the lock is an outside user, and what a locked object points to stays in use.
        if at(i).busy.get() { return; }
        unsafe { &*at(i).value.get() }.pointers(&mut |p| { let s = p.inner().slot.get(); if s > 0 { f(s as usize - 1); } });
    };
    let mut inside = vec![0u32; n];
    for i in 0..n { each(i, &mut |c| inside[c] += 1); }
    let mut used: Vec<bool> = (0..n).map(|i| at(i).strong.get() > inside[i]).collect();
    let mut open: Vec<usize> = (0..n).filter(|i| used[*i]).collect();
    drop(inside);
    while let Some(i) = open.pop() { each(i, &mut |c| if !used[c] { used[c] = true; open.push(c); }); }
    let lost: Vec<Shared<T>> = (0..n).filter(|i| !used[*i]).map(|i| { at(i).strong.set(at(i).strong.get() + 1); Shared(unsafe { &*tracked().list.get() }[i].cast()) }).collect();
    // All of them stay in place until the last value is out, so the order does not matter.
    let values: Vec<T> = lost.iter().map(|p| { let Ok(mut g) = p.lock(); std::mem::replace(&mut *g, T::nothing()) }).collect();
    drop(values);
    lost.len()
}

// SAFETY: only the thread with the turn uses these pointers, see above.
unsafe impl<T: Send> Send for Shared<T> {}
unsafe impl<T: Send> Sync for Shared<T> {}
unsafe impl<T: Send> Send for Weak<T> {}
unsafe impl<T: Send> Sync for Weak<T> {}

#[inline(always)]
fn check() { debug_assert!(crate::threads::may_run(), "a managed object is used by a thread without the turn"); }

impl<T: Object> Shared<T> {
    pub fn new(value: T) -> Shared<T> {
        let p = NonNull::from(Box::leak(Box::new(Inner { strong: Cell::new(1), weak: Cell::new(1), slot: Cell::new(0), busy: Cell::new(false), value: UnsafeCell::new(ManuallyDrop::new(value)) })));
        if T::TRACKED && tracked().on.get() {
            check();
            // SAFETY: nobody else holds a reference into the list.
            let list = unsafe { &mut *tracked().list.get() };
            list.push(p.cast());
            unsafe { p.as_ref() }.slot.set(list.len() as u32);
        }
        Shared(p)
    }
}

impl<T> Shared<T> {

    // SAFETY: a strong pointer keeps the block alive.
    #[inline(always)]
    fn inner(&self) -> &Inner<T> { unsafe { self.0.as_ref() } }

    /// Access to the value, as with a mutex. An object that is locked already is a mistake in the runtime: waiting would
    /// never end.
    #[inline(always)]
    pub fn lock(&self) -> Result<Guard<'_, T>, Infallible> {
        check();
        if self.inner().busy.replace(true) { busy(); }
        Ok(Guard(self))
    }

    pub fn try_lock(&self) -> Option<Guard<'_, T>> {
        check();
        if self.inner().busy.replace(true) { None } else { Some(Guard(self)) }
    }

    pub fn ptr_eq(a: &Shared<T>, b: &Shared<T>) -> bool { a.0 == b.0 }
    pub fn as_ptr(a: &Shared<T>) -> *const () { a.0.as_ptr() as *const () }
    pub fn downgrade(a: &Shared<T>) -> Weak<T> {
        check();
        a.inner().weak.set(a.inner().weak.get() + 1);
        Weak(a.0)
    }

    #[cold]
    #[inline(never)]
    fn last(&mut self) {
        let i = self.0;
        let slot = self.inner().slot.replace(0);
        if slot > 0 { forget(slot); }
        // SAFETY: this was the last strong pointer. The weak count of the strong ones keeps the block until the value is gone.
        unsafe { ManuallyDrop::drop(&mut *i.as_ref().value.get()); }
        drop(Weak(i));
    }
}

#[cold]
#[inline(never)]
fn busy() -> ! { panic!("a managed object is locked twice") }

impl<T> Clone for Shared<T> {
    #[inline(always)]
    fn clone(&self) -> Shared<T> {
        check();
        self.inner().strong.set(self.inner().strong.get() + 1);
        Shared(self.0)
    }
}

impl<T> Drop for Shared<T> {
    #[inline(always)]
    fn drop(&mut self) {
        check();
        let n = self.inner().strong.get() - 1;
        self.inner().strong.set(n);
        if n == 0 { self.last(); }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Shared<T> { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { if self.inner().busy.get() { f.write_str("<locked>") } else { let Ok(g) = self.lock(); (*g).fmt(f) } } }

impl<T> Weak<T> {
    pub fn upgrade(&self) -> Option<Shared<T>> {
        check();
        // SAFETY: a weak pointer keeps the block alive.
        let i = unsafe { self.0.as_ref() };
        if i.strong.get() == 0 { return None; }
        i.strong.set(i.strong.get() + 1);
        Some(Shared(self.0))
    }
    pub fn strong_count(&self) -> usize { unsafe { self.0.as_ref() }.strong.get() as usize }
}

impl<T> Clone for Weak<T> { fn clone(&self) -> Weak<T> { let i = unsafe { self.0.as_ref() }; i.weak.set(i.weak.get() + 1); Weak(self.0) } }

impl<T> Drop for Weak<T> {
    fn drop(&mut self) {
        let i = unsafe { self.0.as_ref() };
        i.weak.set(i.weak.get() - 1);
        // SAFETY: the block came from a Box, and this was the last pointer to it. The value itself is never dropped here.
        if i.weak.get() == 0 { drop(unsafe { Box::from_raw(self.0.as_ptr()) }); }
    }
}

pub struct Guard<'a, T>(&'a Shared<T>);

// SAFETY: the busy flag makes this the only access.
impl<T> Deref for Guard<'_, T> { type Target = T; #[inline(always)] fn deref(&self) -> &T { unsafe { &*self.0.inner().value.get() } } }
impl<T> DerefMut for Guard<'_, T> { #[inline(always)] fn deref_mut(&mut self) -> &mut T { unsafe { &mut *self.0.inner().value.get() } } }
impl<T> Drop for Guard<'_, T> { #[inline(always)] fn drop(&mut self) { self.0.inner().busy.set(false); } }

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    impl Object for Rc<()> { fn nothing() -> Self { Rc::new(()) } }
    impl Object for i32 { fn nothing() -> Self { 0 } }

    /// An object that points to others
    struct Node { to: Vec<Shared<Node>>, _probe: Rc<()> }
    impl Object for Node {
        fn pointers(&self, f: &mut dyn FnMut(&Shared<Node>)) { self.to.iter().for_each(f); }
        fn nothing() -> Node { Node { to: Vec::new(), _probe: Rc::new(()) } }
        const TRACKED: bool = true;
    }

    #[test]
    fn only_unreachable_circles_are_collected() {
        track();
        let probe = Rc::new(());
        let node = |to: &[&Shared<Node>]| Shared::new(Node { to: to.iter().map(|p| (*p).clone()).collect(), _probe: probe.clone() });
        let circle = || { let a = node(&[]); let b = node(&[&a]); a.lock().unwrap().to.push(b.clone()); (a, b) };
        let (kept, _) = circle();
        // Lost: a circle, what only the circle points to, and an object that points to itself.
        let (lost, _) = circle();
        let leaf = node(&[]);
        lost.lock().unwrap().to.push(leaf);
        lost.lock().unwrap().to.push(kept.clone());
        let own = node(&[]);
        own.lock().unwrap().to.push(own.clone());
        let weak = Shared::downgrade(&lost);
        assert_eq!(collect::<Node>(), 0);
        drop((lost, own));
        assert_eq!((count(), collect::<Node>(), count()), (6, 4, 2));
        assert!(weak.upgrade().is_none());
        assert_eq!((Rc::strong_count(&probe), kept.lock().unwrap().to.len(), collect::<Node>()), (3, 1, 0));
        // A locked object is in use.
        let (a, _) = circle();
        let p = a.lock().unwrap();
        assert_eq!(collect::<Node>(), 0);
        drop(p);
        drop(a);
        assert_eq!(collect::<Node>(), 2);
    }

    #[test]
    fn values_live_as_long_as_strong_pointers() {
        let probe = Rc::new(());
        // Rc is not Send, which only matters for sending; the counts are what this looks at.
        let a = Shared::new(probe.clone());
        let (b, w) = (a.clone(), Shared::downgrade(&a));
        drop(a);
        assert_eq!((Rc::strong_count(&probe), w.strong_count()), (2, 1));
        assert!(Shared::ptr_eq(&b, &w.upgrade().unwrap()));
        drop(b);
        assert_eq!(Rc::strong_count(&probe), 1);
        assert!(w.clone().upgrade().is_none());
    }

    #[test]
    fn a_lock_ends_with_its_guard() {
        let a = Shared::new(1);
        *a.lock().unwrap() += 1;
        assert_eq!(*a.lock().unwrap(), 2);
    }

    #[test]
    #[should_panic(expected = "locked twice")]
    fn locking_twice_is_reported() {
        let a = Shared::new(1);
        let _g = a.lock().unwrap();
        let _h = a.lock().unwrap();
    }
}