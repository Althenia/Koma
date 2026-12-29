use std::time::{Duration, Instant};
#[cfg(not(target_os = "macos"))]
use ureq::unversioned::transport::NativeTlsConnector as TlsConnector;
#[cfg(target_os = "macos")]
use ureq::unversioned::transport::RustlsConnector as TlsConnector;
use ureq::{
    Error,
    unversioned::transport::{
        Buffers, ConnectProxyConnector, ConnectionDetails, Connector, NextTimeout, SocksConnector,
        TcpConnector, Transport,
    },
};

pub(super) fn connector() -> impl Connector {
    ().chain(SocksConnector::default())
        .chain(ConnectProxyConnector::default())
        .chain(TcpConnector::default())
        .chain(ReadDeadline)
        .chain(TlsConnector::default())
}

#[derive(Debug)]
struct ReadDeadline;
#[derive(Debug)]
struct Interruptible<T>(T);

impl<T: Transport> Connector<T> for ReadDeadline {
    type Out = Interruptible<T>;
    fn connect(
        &self,
        _: &ConnectionDetails,
        stream: Option<T>,
    ) -> Result<Option<Self::Out>, Error> {
        Ok(stream.map(Interruptible))
    }
}

impl<T: Transport> Transport for Interruptible<T> {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.0.buffers()
    }
    fn is_open(&mut self) -> bool {
        self.0.is_open()
    }
    fn is_tls(&self) -> bool {
        self.0.is_tls()
    }
    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        self.0.transmit_output(amount, timeout)
    }
    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        if self.is_tls() {
            return self.0.await_input(timeout);
        }
        let started = Instant::now();
        let budget = timeout.for_read();
        loop {
            if super::check_read().is_err() {
                return Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted).into());
            }
            let left = budget.after.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(Error::Timeout(budget.reason));
            }
            let span = left.min(Duration::from_millis(100));
            match self.0.await_input(NextTimeout {
                after: span.into(),
                ..budget
            }) {
                Err(Error::Timeout(_)) if span < left => continue,
                response => return response,
            }
        }
    }
}
