//! The terminal a client runs in: raw mode as libuv sets it, its size, and the signals a client outlives while a pager has
//! the terminal.

use std::os::fd::{AsFd, OwnedFd};

use nmux_platform::{RawMode, Shield, Signal, is_terminal, open_slave, set_winsize, signal_number, window_size};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{InputModes, LocalModes, OutputModes, SpecialCodeIndex, tcgetattr};

/// A pty: its master and its slave.
fn pty() -> (OwnedFd, OwnedFd) {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let name = ptsname(&master, Vec::new()).unwrap();
    let slave = open_slave(name.to_str().unwrap()).unwrap();
    (master, slave)
}

#[test]
fn raw_mode_is_libuvs_and_the_modes_come_back_when_it_goes() {
    let (_master, slave) = pty();
    let before = tcgetattr(&slave).unwrap();
    assert!(before.local_modes.contains(LocalModes::ICANON | LocalModes::ECHO | LocalModes::ISIG));
    {
        let raw = RawMode::enter(slave.as_fd()).unwrap();
        let t = tcgetattr(&slave).unwrap();
        assert!(
            !t.local_modes.intersects(LocalModes::ICANON | LocalModes::ECHO | LocalModes::ISIG | LocalModes::IEXTEN)
        );
        assert!(!t.input_modes.intersects(InputModes::ICRNL | InputModes::IXON | InputModes::BRKINT));
        assert!(t.output_modes.contains(OutputModes::ONLCR | OutputModes::OPOST), "output is still processed");
        assert_eq!(t.special_codes[SpecialCodeIndex::VMIN], 1);
        raw.restore().unwrap();
        assert!(tcgetattr(&slave).unwrap().local_modes.contains(LocalModes::ICANON));
        raw.again().unwrap();
        assert!(!tcgetattr(&slave).unwrap().local_modes.contains(LocalModes::ICANON));
    }
    let after = tcgetattr(&slave).unwrap();
    // PENDIN is the driver's own: a BSD tty sets it when canonical mode comes back, to read again what was typed meanwhile
    assert_eq!(after.local_modes - LocalModes::PENDIN, before.local_modes - LocalModes::PENDIN);
    assert_eq!(after.input_modes, before.input_modes);
}

#[test]
fn a_terminal_says_its_size_and_a_pipe_is_no_terminal() {
    let (master, slave) = pty();
    set_winsize(master.as_fd(), 132, 43).unwrap();
    assert_eq!(window_size(slave.as_fd()).unwrap(), (132, 43));
    assert!(is_terminal(slave.as_fd()));
    let (read, _write) = rustix::pipe::pipe().unwrap();
    assert!(!is_terminal(read.as_fd()));
}

#[test]
fn signals_are_named_as_node_names_them() {
    assert_eq!(signal_number("SIGTERM"), Some(libc::SIGTERM));
    assert_eq!(signal_number("SIGQUIT"), Some(libc::SIGQUIT));
    assert_eq!(signal_number("SIGNOPE"), None);
}

#[test]
fn a_shield_outlives_the_signals_a_pager_shares_with_this_process() {
    let shield = Shield::raise(&[Signal::Int, Signal::Quit]).unwrap();
    // To this thread, which has them before `raise` returns. One sent to the process could be taken by another of the
    // test's threads later, once the shield is gone, and end it.
    for signal in [libc::SIGINT, libc::SIGQUIT] {
        // SAFETY: raise only sends a signal, whose handler, the shield's, does nothing.
        assert_eq!(unsafe { libc::raise(signal) }, 0);
    }
    // Still here: the test would have ended with the process otherwise.
    drop(shield);
}
