use invoice_finder::{download_original_pdf, Invoice};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn direct_link_xml(url: &str) -> String {
    format!(
        r#"<HDon><DLHDon Id="Id-999"><TTChung>
        <KHMSHDon>1</KHMSHDon><KHHDon>1C25TAA</KHHDon><SHDon>00000042</SHDon>
        <NLap>2025-09-22</NLap><MSTTCGP>0100107370</MSTTCGP>
        </TTChung><NDHDon>
        <NBan><Ten>Công ty X</Ten><MST>0100107370</MST></NBan>
        <NMua><Ten>Người mua</Ten><MST>0109744141</MST></NMua>
        <DSHHDVu><HHDVu><STT>1</STT><THHDVu>Sản phẩm A</THHDVu><ThTien>100</ThTien></HHDVu></DSHHDVu>
        <TToan><TgTCThue>100</TgTCThue><TgTThue>8</TgTThue><TgTTTBSo>108</TgTTTBSo>
        <CTTKhac><TTin><TTruong>downloadpdf</TTruong><KDLieu>String</KDLieu><DLieu>{url}</DLieu></TTin></CTTKhac>
        </TToan></NDHDon></DLHDon></HDon>"#
    )
}

#[tokio::test]
async fn downloads_direct_link_pdf() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept");
        let mut buf = [0u8; 4096];
        let _ = socket.read(&mut buf).await;
        let body = b"%PDF-1.4\nfake invoice body";
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(body);
        socket.write_all(&response).await.expect("write response");
        socket.shutdown().await.ok();
    });

    let xml = direct_link_xml(&format!("http://{addr}/invoice.pdf"));
    let invoice = Invoice::from_xml(&xml).expect("parse xml");
    let pdf = download_original_pdf(&invoice, None)
        .await
        .expect("download");
    assert!(pdf.bytes.starts_with(b"%PDF-1.4"));
    assert_eq!(pdf.provider, "Direct link");
    server.await.ok();
}

#[tokio::test]
async fn custom_provider_can_be_registered() {
    use invoice_finder::{
        BoxFuture, CaptchaConfig, DownloadContext, Downloader, InvoiceProvider, ProviderRegistry,
        Result,
    };

    struct CustomProvider;
    impl InvoiceProvider for CustomProvider {
        fn name(&self) -> &'static str {
            "Custom provider"
        }
        fn detect(&self, invoice: &Invoice) -> bool {
            invoice.nbmst == "9999999999"
        }
        fn download<'a>(
            &'a self,
            _ctx: &'a DownloadContext,
            _invoice: &'a Invoice,
            _jwt: Option<&'a str>,
        ) -> BoxFuture<'a, Result<Vec<u8>>> {
            Box::pin(async { Ok(b"%PDF-1.4 custom".to_vec()) })
        }
    }

    let mut registry = ProviderRegistry::empty();
    registry.register(CustomProvider);
    let invoice = Invoice::from_json_str(r#"{"nbmst":"9999999999"}"#).unwrap();
    let downloader = Downloader::with_captcha(CaptchaConfig::default())
        .unwrap()
        .with_registry(registry);
    let pdf = downloader.download(&invoice, None).await.expect("download");
    assert_eq!(pdf.provider, "Custom provider");
    assert_eq!(pdf.as_bytes(), b"%PDF-1.4 custom");
}

#[test]
fn with_captcha_usage_only_mutates_the_clone() {
    use invoice_finder::{CaptchaConfig, Downloader};

    let base = Downloader::with_captcha(CaptchaConfig::default()).expect("downloader");
    let user = base
        .clone()
        .with_captcha_usage("user-1", Some("user@example.com"));
    assert!(base.captcha_config().usage_user.is_none());
    let usage = user
        .captcha_config()
        .usage_user
        .as_ref()
        .expect("usage user");
    assert_eq!(usage.user_id, "user-1");
    assert_eq!(usage.user_email.as_deref(), Some("user@example.com"));

    let no_user = base
        .clone()
        .with_captcha_usage("  ", Some("user@example.com"));
    assert!(no_user.captcha_config().usage_user.is_none());
}
