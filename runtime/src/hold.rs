//! The process around each program that `work` starts: this program again, with only the
//! environment that the program may have. It adopts all that the program leaves behind, and
//! ends all of it when it is told to, or when the worker is gone. It also passes on what the
//! program gets to read, and is the other end of its terminal, if it wants one.
use crate::programs::{as_group, AS_WELL, POLITE, SWEEP};
use rustix::fs::{openat, Mode, OFlags, CWD};
use rustix::process::{ioctl_tiocsctty, kill_process_group, set_child_subreaper, setsid, wait, Pid, Signal, WaitOptions};
use rustix::pty::{grantpt, ioctl_tiocgptpeer, openpt, unlockpt, OpenptFlags};
use rustix::termios::{tcgetattr, tcsetattr, tcsetwinsize, LocalModes, OptionalActions, Winsize};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How wide such a terminal is. Many programs break their lines there.
const SIZE: Winsize = Winsize { ws_row: 50, ws_col: 200, ws_xpixel: 0, ws_ypixel: 0 };
/// How long the worker may take to fetch the files that a program has made.
const FETCHED: Duration = Duration::from_secs(600);
/// In this group is the worker itself, with all processes like this one.
pub(crate) const WORKERS: &str = "worker";

/// What the worker wants from this process, as letters in its first argument.
#[derive(Clone, Copy, Default)]
pub(crate) struct Wants {
    /// The folder is there already, with files in it.
    pub filled: bool,
    /// The folder stays until the worker has looked into it.
    pub keeps: bool,
    pub input: bool,
    pub terminal: bool,
}
impl Wants {
    pub(crate) fn letters(self) -> String {
        let all = [(self.filled, 'f'), (self.keeps, 'k'), (self.input, 'i'), (self.terminal, 't')];
        // Never empty, so that it is always there.
        std::iter::once('-').chain(all.iter().filter(|x| x.0).map(|x| x.1)).collect()
    }
    fn read(s: &str) -> Wants {
        Wants { filled: s.contains('f'), keeps: s.contains('k'), input: s.contains('i'), terminal: s.contains('t') }
    }
}

enum News {
    Stop,
    /// Someone told this process itself to end, as systemd does with all of a service at once.
    Told,
    /// It has ended, with what there is to say about that.
    Over(String),
    /// Nothing that it started is there any more.
    Alone,
}
/// Runs one program, and ends all that it started. Its own input is the line to the worker:
/// `i` and a line of input, `c` for the end of that, `s` to stop. When the line ends, that
/// means stop too.
pub(crate) fn hold() -> Result<(), String> {
    const ONLY: &str = "only `work` starts this";
    let mut args = std::env::args_os().skip(2);
    let (Some(wants), Some(group), Some(folder), Some(path)) = (args.next(), args.next(), args.next(), args.next()) else { return Err(ONLY.into()) };
    let (wants, group) = (Wants::read(&wants.to_string_lossy()), Some(PathBuf::from(group)).filter(|g| g.is_absolute()));
    let mut line = UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned().map_err(|e| e.to_string())?);
    line.peer_addr().map_err(|_| ONLY)?;
    // What loses its parent in here comes to this process, wherever it went.
    set_child_subreaper(Some(rustix::process::getpid())).map_err(|e| e.to_string())?;
    // Before there is a program, because this has to last longer than that.
    let (tell, news) = mpsc::channel();
    told(tell.clone())?;
    if !wants.filled {
        // One that is there already is not ours, so this fails, and nothing of it is removed.
        std::fs::DirBuilder::new().mode(0o700).create(&folder).map_err(|e| e.to_string())?;
    }
    let (give, gets) = mpsc::channel();
    let ear = line.try_clone().map_err(|e| e.to_string())?;
    let stop = tell.clone();
    // Before the program starts too, because the worker can be gone by now.
    let ear = std::thread::spawn(move || hear(ear, &give, &stop));
    let mut command = Command::new(&path);
    command.args(args).current_dir(&folder);
    let mut keeps = wants.keeps;
    let started = inside(group.as_deref(), || if wants.terminal { in_terminal(&command) } else { plainly(command, wants.input) });
    let said = match started {
        Err(e) => format!("none {e}"),
        Ok(Started { child, input, output, slave }) => {
            // Not from here, because a program that does not read would hold this up.
            let terminal = slave.is_some();
            std::thread::spawn(move || pass_on(input, &gets, terminal));
            let said = watch_over(child.id(), &line, tell, &news, group.as_deref());
            drop(slave);
            // What it said last can still be on its way.
            let end = Instant::now() + SWEEP;
            while output.as_ref().is_some_and(|o| !o.is_finished()) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            // Then something still has the terminal, and the worker would wait for that.
            keeps &= output.is_none_or(|o| o.is_finished());
            said
        }
    };
    if !keeps {
        let _ = clear(Path::new(&folder));
    }
    // The worker listens until nobody can write there any more.
    if let Ok(nothing) = File::options().write(true).open("/dev/null") {
        let _ = rustix::stdio::dup2_stdout(&nothing).and_then(|()| rustix::stdio::dup2_stderr(&nothing));
    }
    let _ = writeln!(line, "{said}");
    if keeps {
        let end = Instant::now() + FETCHED;
        while !ear.is_finished() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = clear(Path::new(&folder));
    }
    Ok(())
}
/// Removes the folder of a run. A program can leave folders in there that nobody may write
/// in, as an unpacked archive has them, and then only root can remove what is in those. So
/// when it does not go, their owner gets that right, and it is tried once more.
pub(crate) fn clear(folder: &Path) -> std::io::Result<()> {
    let gone = || std::fs::remove_dir_all(folder).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) });
    gone().or_else(|_| {
        if let Some(top) = opened(CWD, folder) {
            open_up(top);
        }
        gone()
    })
}
/// Never what a link leads to.
fn opened(at: impl AsFd, name: impl rustix::path::Arg) -> Option<OwnedFd> {
    openat(at, name, OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty()).ok()
}
/// Lets the owner of a folder and of each folder in it do everything there. By what is open
/// and not by its name, which can be something else a moment later.
fn open_up(folder: OwnedFd) {
    let this = format!("/proc/self/fd/{}", folder.as_raw_fd());
    let Ok(is) = std::fs::metadata(&this) else { return };
    let mut may = is.permissions();
    may.set_mode(may.mode() | 0o700);
    let _ = std::fs::set_permissions(&this, may);
    let inside = std::fs::read_dir(&this).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()));
    inside.filter_map(|e| opened(&folder, e.file_name())).for_each(open_up);
}
/// What the worker says, until it is not there any more.
fn hear(line: UnixStream, give: &mpsc::Sender<Option<Vec<u8>>>, stop: &mpsc::Sender<News>) {
    let mut line = BufReader::new(line);
    let mut said = vec![];
    while let Ok(1..) = line.read_until(b'\n', &mut said) {
        // Only half of it came, so the worker is gone.
        if said.last() != Some(&b'\n') {
            break;
        }
        match said[0] {
            b'i' => _ = give.send(Some(said[1..].to_vec())),
            b'c' => _ = give.send(None),
            _ => _ = stop.send(News::Stop),
        }
        said.clear();
    }
    let _ = stop.send(News::Stop);
}
/// Gives the program what there is to read, until someone ends that.
fn pass_on(input: Option<Box<dyn Write + Send>>, gets: &mpsc::Receiver<Option<Vec<u8>>>, terminal: bool) {
    let Some(mut input) = input else { return };
    while let Ok(Some(line)) = gets.recv() {
        if input.write_all(&line).and_then(|()| input.flush()).is_err() {
            return;
        }
    }
    // At the start of a line, this is what ends the input in a terminal. Anywhere else, the
    // end of the pipe says it.
    if terminal {
        let _ = input.write_all(&[4]);
    }
}

struct Started {
    child: Child,
    input: Option<Box<dyn Write + Send>>,
    /// What passes on what comes out of a terminal.
    output: Option<JoinHandle<()>>,
    /// As long as this is open, the terminal stays, whoever else closes it.
    slave: Option<OwnedFd>,
}
fn plainly(mut c: Command, input: bool) -> std::io::Result<Started> {
    let mut child = c.stdin(if input { Stdio::piped() } else { Stdio::null() }).process_group(0).spawn()?;
    let input = child.stdin.take().map(|i| Box::new(i) as Box<dyn Write + Send>);
    Ok(Started { child, input, output: None, slave: None })
}
/// Starts it at a terminal of its own. Only a process that begins a session can have one, and
/// becomes the program after that. See `seat`.
fn in_terminal(program: &Command) -> std::io::Result<Started> {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let slave = ioctl_tiocgptpeer(&master, OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    let mut modes = tcgetattr(&slave)?;
    // Or all that it gets to read would come out again.
    modes.local_modes.remove(LocalModes::ECHO);
    tcsetattr(&slave, OptionalActions::Now, &modes)?;
    tcsetwinsize(&slave, SIZE)?;
    let mut c = Command::new("/proc/self/exe");
    c.arg("seat").arg(program.get_program()).args(program.get_args());
    c.stdin(slave.try_clone()?).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(folder) = program.get_current_dir() {
        c.current_dir(folder);
    }
    let mut child = c.spawn()?;
    // It says why it could not become the program. If it did, nobody is left who could.
    let mut why = String::new();
    if let Some(mut said) = child.stdout.take() {
        said.read_to_string(&mut why)?;
    }
    if !why.is_empty() {
        child.wait()?;
        return Err(std::io::Error::other(why));
    }
    let (mut from, to) = (File::from(master.try_clone()?), File::from(master));
    // Without a buffer in between, which would keep the end of it.
    let mut out = File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
    let output = std::thread::spawn(move || {
        // It ends with an error once nobody has the terminal any more.
        let _ = std::io::copy(&mut from, &mut out);
    });
    Ok(Started { child, input: Some(Box::new(to)), output: Some(output), slave: Some(slave) })
}
/// Takes the terminal that is its input, and becomes the program.
pub(crate) fn seat() -> Result<(), String> {
    let mut args = std::env::args_os().skip(2);
    let Some(path) = args.next() else { return Err("only `work` starts this".into()) };
    // `exec` puts the terminal in place of this one, also when it fails after that.
    let mut said = File::from(std::io::stdout().as_fd().try_clone_to_owned().map_err(|e| e.to_string())?);
    let sit = || -> std::io::Result<std::io::Error> {
        setsid()?;
        let terminal = std::io::stdin();
        ioctl_tiocsctty(&terminal)?;
        let same = || terminal.as_fd().try_clone_to_owned();
        Ok(Command::new(&path).args(args).stdin(same()?).stdout(same()?).stderr(same()?).exec())
    };
    let why = match sit() { Ok(e) | Err(e) => e };
    let _ = write!(said, "{why}");
    std::process::exit(1)
}

/// Does this as a member of the group with the limits of the program, so that what starts in
/// there is in it from the beginning.
fn inside<T>(group: Option<&Path>, start: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    let Some(group) = group else { return start() };
    as_group(group)?;
    let done = start();
    let _ = as_group(&group.with_file_name(WORKERS));
    done
}

/// Without this, the end of the service would end this process at once, and nobody would let
/// the program end by itself, or take away its folder.
fn told(tell: mpsc::Sender<News>) -> Result<(), String> {
    use tokio::signal::unix::{signal, SignalKind};
    let main = crate::server::one_thread()?;
    let on = |kind| {
        let _in = main.enter();
        signal(kind).map_err(|e| e.to_string())
    };
    let (mut a, mut b, mut c) = (on(SignalKind::terminate())?, on(SignalKind::interrupt())?, on(SignalKind::hangup())?);
    std::thread::spawn(move || main.block_on(async {
        loop {
            tokio::select! { _ = a.recv() => {}, _ = b.recv() => {}, _ = c.recv() => {} }
            let _ = tell.send(News::Told);
        }
    }));
    Ok(())
}
fn watch_over(id: u32, line: &UnixStream, tell: mpsc::Sender<News>, news: &mpsc::Receiver<News>, group: Option<&Path>) -> String {
    let Some(pid) = i32::try_from(id).ok().and_then(Pid::from_raw) else { return "none it has no number".into() };
    let mut line = line;
    let _ = writeln!(line, "pid {id}");
    std::thread::spawn(move || loop {
        match wait(WaitOptions::empty()) {
            Ok(Some((who, how))) if who == pid => {
                let said = match (how.exit_status(), how.terminating_signal()) {
                    (Some(n), _) => format!("code {n}"),
                    (_, n) => format!("signal {}", n.unwrap_or(0)),
                };
                let _ = tell.send(News::Over(said));
            }
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => {
                let _ = tell.send(News::Alone);
                return;
            }
        }
    });
    let end = |s: Signal| _ = kill_process_group(pid, s);
    let (mut said, mut alone, mut told, mut until) = (None, false, false, None::<Instant>);
    while said.is_none() && !alone {
        let next = match until {
            None => news.recv().ok(),
            Some(t) => news.recv_timeout(t.saturating_duration_since(Instant::now())).ok(),
        };
        match next {
            Some(n @ (News::Stop | News::Told)) => {
                told |= matches!(n, News::Told);
                end(Signal::TERM);
                until = until.or(Some(Instant::now() + POLITE));
            }
            Some(News::Over(s)) => said = Some(s),
            Some(News::Alone) => alone = true,
            None => {
                end(Signal::KILL);
                until = Some(Instant::now() + POLITE);
            }
        }
    }
    // What it left behind has no use any more. Each that ends can leave us others.
    let last = Instant::now() + SWEEP;
    end(Signal::KILL);
    // The kernel ends all of a group at once, also one that starts others all the time.
    if let Some(group) = group {
        let _ = std::fs::write(group.join("cgroup.kill"), "1");
    }
    while !alone && Instant::now() < last {
        for p in children() {
            let _ = rustix::process::kill_process(p, Signal::KILL);
        }
        match news.recv_timeout(Duration::from_millis(20)) {
            Ok(News::Alone) => alone = true,
            Ok(News::Told) => told = true,
            _ => {}
        }
    }
    // The end of the service can have reached the program before it reaches this process.
    told |= until.is_none() && matches!(news.recv_timeout(AS_WELL), Ok(News::Told));
    format!("{}{}{}", if alone { "" } else { "left\n" }, if told { "told\n" } else { "" }, said.unwrap_or_else(|| "signal 0".into()))
}
/// Every process that has this one as its parent.
fn children() -> Vec<Pid> {
    let me = std::process::id();
    let parent = |stat: &str| stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse::<u32>().ok();
    let all = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let numbers = all.filter_map(|e| e.file_name().to_str()?.parse::<i32>().ok());
    numbers.filter(|n| std::fs::read_to_string(format!("/proc/{n}/stat")).is_ok_and(|s| parent(&s) == Some(me))).filter_map(Pid::from_raw).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_nobody_may_write_in_goes_too() {
        let top = std::env::temp_dir().join(format!("op-hold-test-{}", std::process::id()));
        let (run, other) = (top.join("run"), top.join("other"));
        std::fs::create_dir_all(run.join("pkg/mod/deep")).unwrap();
        std::fs::create_dir_all(other.join("stays")).unwrap();
        std::fs::write(run.join("pkg/mod/file"), "x").unwrap();
        std::os::unix::fs::symlink(&other, run.join("pkg/link")).unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let set = |p: &Path, m| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        let close = || [(other.clone(), 0o555), (run.join("pkg/mod/deep"), 0o500), (run.join("pkg/mod"), 0), (run.join("pkg"), 0o555)].map(|(p, m)| set(&p, m));
        close();
        open_up(opened(CWD, &run).unwrap());
        assert_eq!([run.join("pkg"), run.join("pkg/mod"), run.join("pkg/mod/deep"), other.clone()].map(|p| mode(&p)), [0o755, 0o700, 0o700, 0o555]);
        // A link in place of the folder itself is not followed either.
        std::os::unix::fs::symlink(&other, top.join("link")).unwrap();
        assert!(opened(CWD, top.join("link")).is_none());
        close();
        clear(&run).unwrap();
        assert!(!run.exists() && other.join("stays").exists() && clear(&run).is_ok());
        set(&other, 0o755);
        clear(&top).unwrap();
    }
}
