//! Choosing a VM's display protocol (VNC or SPICE) and video card.

use vo_model::Domain;

const ROUTER: &str = include_str!("fixtures/router-no-video.xml");

const SPICE_VM: &str = "<domain type='kvm'>
  <name>desk</name>
  <memory unit='KiB'>4194304</memory>
  <devices>
    <channel type='spicevmc'><target type='virtio' name='com.redhat.spice.0'/></channel>
    <channel type='unix'><target type='virtio' name='org.qemu.guest_agent.0'/></channel>
    <redirdev bus='usb' type='spicevmc'/>
    <graphics type='spice' port='-1' autoport='yes' tlsPort='-1' defaultMode='any'>
      <listen type='address' address='0.0.0.0'/>
      <image compression='off'/>
      <clipboard copypaste='no'/>
    </graphics>
    <audio id='1' type='spice'/>
    <video>
      <model type='qxl' ram='65536' vram='65536' heads='1'/>
      <address type='pci' domain='0x0000' bus='0x00' slot='0x01' function='0x0'/>
    </video>
  </devices>
</domain>";

fn reparse(d: &Domain) -> Domain {
    Domain::parse(&d.to_xml()).expect("valid XML")
}

#[test]
fn the_router_reads_as_spice_with_no_video_card() {
    let d = Domain::parse(ROUTER).unwrap();
    assert_eq!(d.display_protocol().as_deref(), Some("spice"));
    assert_eq!(d.video_model().as_deref(), Some("none"));
    assert!(!d.has_video());
}

#[test]
fn switching_spice_to_vnc_keeps_where_it_listens_and_drops_spice_only_devices() {
    let mut d = Domain::parse(SPICE_VM).unwrap();
    d.set_display_protocol("vnc");
    let d = reparse(&d);
    assert_eq!(d.displays(), vec!["vnc".to_owned()]);
    let xml = d.to_xml();
    assert!(xml.contains("address=\"0.0.0.0\""), "{xml}");
    assert!(!xml.contains("spicevmc"), "{xml}");
    assert!(!xml.contains("tlsPort"), "{xml}");
    assert!(!xml.contains("<image"), "{xml}");
    assert!(!xml.contains("<clipboard"), "{xml}");
    assert!(!xml.contains("type=\"spice\""), "{xml}");
    assert!(xml.contains("org.qemu.guest_agent.0"), "{xml}");
}

#[test]
fn switching_to_vnc_turns_spice_opengl_into_off_screen_rendering() {
    let mut d = Domain::parse(SPICE_VM).unwrap();
    d.set_video_model("virtio");
    d.set_display3d(&vo_model::Display3d {
        accel: vo_model::Accel::Virgl,
        render_node: None,
    });
    assert!(d.set_spice_gl(true));
    d.set_display_protocol("vnc");
    let d = reparse(&d);
    assert!(!d.spice_gl());
    assert_eq!(d.display_protocol().as_deref(), Some("vnc"));
    assert!(d.displays().iter().any(|k| k == "egl-headless"));
    assert_eq!(d.display3d().accel, vo_model::Accel::Virgl);
}

#[test]
fn switching_vnc_to_spice_keeps_the_port() {
    let mut d = Domain::parse(
        "<domain type='kvm'><name>a</name><devices>\
         <graphics type='vnc' port='5905' autoport='no'><listen type='address' address='127.0.0.1'/></graphics>\
         </devices></domain>",
    )
    .unwrap();
    d.set_display_protocol("spice");
    let d = reparse(&d);
    assert_eq!(d.displays(), vec!["spice".to_owned()]);
    assert!(d.to_xml().contains("port=\"5905\""));
}

#[test]
fn choosing_a_protocol_leaves_one_console_display() {
    let mut d = Domain::parse(
        "<domain type='kvm'><name>a</name><devices>\
         <graphics type='spice' autoport='yes'/><graphics type='vnc' autoport='yes'/>\
         </devices></domain>",
    )
    .unwrap();
    assert_eq!(d.display_protocol().as_deref(), Some("spice"));
    d.set_display_protocol("vnc");
    assert_eq!(reparse(&d).displays(), vec!["vnc".to_owned()]);
}

#[test]
fn a_vm_with_no_display_gets_one_on_localhost() {
    let mut d = Domain::parse("<domain type='kvm'><name>a</name><devices/></domain>").unwrap();
    assert_eq!(d.display_protocol(), None);
    d.set_display_protocol("spice");
    let d = reparse(&d);
    assert_eq!(d.displays(), vec!["spice".to_owned()]);
    assert!(d.to_xml().contains("address=\"127.0.0.1\""));
}

#[test]
fn the_same_protocol_changes_nothing() {
    let mut d = Domain::parse(SPICE_VM).unwrap();
    let before = d.to_xml();
    d.set_display_protocol("spice");
    assert_eq!(d.to_xml(), before);
}

#[test]
fn giving_the_router_a_video_card_gives_it_a_screen() {
    let mut d = Domain::parse(ROUTER).unwrap();
    d.set_video_model("virtio");
    let d = reparse(&d);
    assert_eq!(d.video_model().as_deref(), Some("virtio"));
    assert!(d.has_video());
}

#[test]
fn a_new_video_model_drops_the_old_cards_sizes_and_slot() {
    let mut d = Domain::parse(SPICE_VM).unwrap();
    d.set_video_model("vga");
    let xml = reparse(&d).to_xml();
    assert!(xml.contains("type=\"vga\""), "{xml}");
    assert!(xml.contains("heads=\"1\""), "{xml}");
    assert!(!xml.contains("vram"), "{xml}");
    assert!(!xml.contains("slot=\"0x01\""), "{xml}");
}

#[test]
fn no_video_card_leaves_a_single_video_element() {
    let mut d = Domain::parse(
        "<domain type='kvm'><name>a</name><devices>\
         <video><model type='virtio'/></video><video><model type='virtio'/></video>\
         </devices></domain>",
    )
    .unwrap();
    d.set_video_model("none");
    let d = reparse(&d);
    assert_eq!(d.to_xml().matches("<video").count(), 1);
    assert!(!d.has_video());
}

#[test]
fn a_non_virtio_card_turns_3d_off() {
    let mut d = Domain::parse(SPICE_VM).unwrap();
    d.set_video_model("virtio");
    d.set_display3d(&vo_model::Display3d {
        accel: vo_model::Accel::Virgl,
        render_node: None,
    });
    d.set_video_model("qxl");
    let d = reparse(&d);
    assert_eq!(d.display3d().accel, vo_model::Accel::Basic);
    assert!(!d.displays().iter().any(|k| k == "egl-headless"));
}
