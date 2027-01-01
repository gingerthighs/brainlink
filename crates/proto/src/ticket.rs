//! An invitation: where the server is, plus a one-time secret.

use data_encoding::BASE64URL_NOPAD;
use iroh_base::EndpointAddr;

const PREFIX: &str = "brain1";

pub fn encode(addr: &EndpointAddr, secret: &[u8; 16]) -> String {
    let bytes = postcard::to_stdvec(&(addr, secret)).expect("plain data always encodes");
    format!("{PREFIX}{}", BASE64URL_NOPAD.encode(&bytes))
}

pub fn decode(code: &str) -> Option<(EndpointAddr, [u8; 16])> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = BASE64URL_NOPAD.decode(code.strip_prefix(PREFIX)?.as_bytes()).ok()?;
    postcard::from_bytes(&bytes).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let addr = iroh_base::EndpointAddr::new(iroh_base::SecretKey::from_bytes(&[7; 32]).public())
            .with_ip_addr("192.168.1.2:4817".parse().unwrap());
        let code = super::encode(&addr, &[9; 16]);
        assert_eq!(super::decode(&format!(" {code}\n")), Some((addr, [9; 16])));
        assert_eq!(super::decode("brain1xxxx"), None);
        assert_eq!(super::decode("hello"), None);
    }
}
