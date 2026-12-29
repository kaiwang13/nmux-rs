//! The terminal a client runs in, as Node's `tty.ReadStream` and `tty.WriteStream` gave it to the Node client: whether a
//! descriptor is one, its size, and raw mode as libuv sets it.

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::Duration;

use rustix::termios::{
    ControlModes, InputModes, LocalModes, OptionalActions, OutputModes, SpecialCodeIndex, Termios, tcgetattr,
    tcgetwinsize, tcsetattr,
};

/// Whether `fd` is a terminal.
pub fn is_terminal(fd: BorrowedFd<'_>) -> bool {
    rustix::termios::isatty(fd)
}

/// The size of the terminal `fd` is on, as columns and rows. Either can be 0, where nobody has said.
pub fn window_size(fd: BorrowedFd<'_>) -> io::Result<(u16, u16)> {
    let size = tcgetwinsize(fd)?;
    Ok((size.ws_col, size.ws_row))
}

/// Whether there is something to read on `fd` within `wait`.
pub fn readable_within(fd: BorrowedFd<'_>, wait: Duration) -> bool {
    let mut fds = [rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN)];
    let wait = rustix::event::Timespec::try_from(wait).ok();
    rustix::event::poll(&mut fds, wait.as_ref()).is_ok_and(|n| n > 0)
}

/// A terminal in raw mode, as `setRawMode(true)` leaves one: no echo, no line editing, no signals from keys and no
/// translation of what is typed, a byte at a time. Output is still processed, so a bare LF still becomes CRLF. The modes it
/// had are put back when this is dropped.
#[derive(Debug)]
pub struct RawMode {
    fd: OwnedFd,
    saved: Termios,
}

impl RawMode {
    /// Puts the terminal `fd` is on into raw mode, keeping the modes it had.
    pub fn enter(fd: BorrowedFd<'_>) -> io::Result<Self> {
        let saved = tcgetattr(fd)?;
        let raw = Self { fd: fd.try_clone_to_owned()?, saved };
        raw.again()?;
        Ok(raw)
    }

    /// The same for a terminal that is in raw mode already, from another that had it and left it so: `saved` is what that one's
    /// [`Self::saved`] said.
    #[allow(clippy::useless_conversion)] // the flags have 32 bits on Linux, and 64 on macOS
    pub fn adopt(fd: BorrowedFd<'_>, saved: [u64; 6]) -> io::Result<Self> {
        let mut modes = tcgetattr(fd)?;
        let flags = |n: u64| n.try_into().map_err(|_| io::Error::from(io::ErrorKind::InvalidInput));
        let [input, output, control, local, min, time] = saved;
        modes.input_modes = InputModes::from_bits_retain(flags(input)?);
        modes.output_modes = OutputModes::from_bits_retain(flags(output)?);
        modes.control_modes = ControlModes::from_bits_retain(flags(control)?);
        modes.local_modes = LocalModes::from_bits_retain(flags(local)?);
        let byte = |n: u64| u8::try_from(n).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput));
        modes.special_codes[SpecialCodeIndex::VMIN] = byte(min)?;
        modes.special_codes[SpecialCodeIndex::VTIME] = byte(time)?;
        let raw = Self { fd: fd.try_clone_to_owned()?, saved: modes };
        raw.again()?;
        Ok(raw)
    }

    /// The modes it had before, as far as raw mode changes them, for [`Self::adopt`].
    #[allow(clippy::useless_conversion)] // as in `adopt`
    pub fn saved(&self) -> [u64; 6] {
        let s = &self.saved;
        [
            s.input_modes.bits().into(),
            s.output_modes.bits().into(),
            s.control_modes.bits().into(),
            s.local_modes.bits().into(),
            s.special_codes[SpecialCodeIndex::VMIN].into(),
            s.special_codes[SpecialCodeIndex::VTIME].into(),
        ]
    }

    /// Raw mode once more, for a terminal something else may have changed meanwhile, such as a pager that died.
    pub fn again(&self) -> io::Result<()> {
        let mut t = self.saved.clone();
        t.input_modes -=
            InputModes::BRKINT | InputModes::ICRNL | InputModes::INPCK | InputModes::ISTRIP | InputModes::IXON;
        t.output_modes |= OutputModes::ONLCR;
        t.control_modes |= ControlModes::CS8;
        t.local_modes -= LocalModes::ECHO | LocalModes::ICANON | LocalModes::IEXTEN | LocalModes::ISIG;
        t.special_codes[SpecialCodeIndex::VMIN] = 1;
        t.special_codes[SpecialCodeIndex::VTIME] = 0;
        Ok(tcsetattr(&self.fd, OptionalActions::Drain, &t)?)
    }

    /// The modes it had before.
    pub fn restore(&self) -> io::Result<()> {
        Ok(tcsetattr(&self.fd, OptionalActions::Drain, &self.saved)?)
    }

    /// The terminal.
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        // A terminal that has gone cannot be given its modes back, and nothing else is left to do with it.
        let _ = self.restore();
    }
}
