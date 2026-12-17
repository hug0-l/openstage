use openstage_core::descriptor::{parse_output_descriptor, parse_source_descriptor};

const SOURCE: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<source name="asio-capture" vendor="Example Inc." supports_dynamic_sources="false" source_categories="AudioCapture">
  <library name="asio-capture" version="5.02" supports_sdk="1.4"/>
  <buffering allowconfigure="true"/>
  <format type="audio">
    <option compressor="pcm" samplerate="48000" channels="2" bitspersample="16" value="0">
      <title lang="en" value="48 kHz 16bit"/>
    </option>
  </format>
  <input type="audio"/>
</source>
"#;

const OUTPUT: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<output name="NDIOutput" vendor="Example Inc.">
	<library name="NDIOutput" version="1.0"/>
	<preset>
		<parameter name="Width" min="100" max="1920"/>
		<parameter name="Height" min="100" max="1080"/>
	</preset>
	<destination>
		<parameter name="Protocol" type="int" global="false">
			<option value="0"><title lang="en" value="TCP"/></option>
			<option value="1"><title lang="en" value="UDP"/></option>
		</parameter>
	</destination>
</output>
"#;

#[test]
fn parses_source_descriptor_grammar() {
    let d = parse_source_descriptor(SOURCE).unwrap();
    assert_eq!(d.name, "asio-capture");
    assert_eq!(d.vendor, "Example Inc.");
    assert!(!d.supports_dynamic_sources);
    assert_eq!(d.source_categories, vec!["AudioCapture".to_string()]);
    assert_eq!(d.library_name, "asio-capture");
    assert_eq!(d.library_version, "5.02");
    assert_eq!(d.supports_sdk, "1.4");
    assert!(parse_source_descriptor("<output/>").is_err());
}

#[test]
fn parses_output_descriptor_grammar() {
    let d = parse_output_descriptor(OUTPUT).unwrap();
    assert_eq!(d.name, "NDIOutput");
    assert_eq!(d.vendor, "Example Inc.");
    assert_eq!(d.library_name, "NDIOutput");
    assert_eq!(d.library_version, "1.0");
    assert_eq!(d.preset_parameters, vec!["Width".to_string(), "Height".to_string()]);
    assert_eq!(d.destination_parameters, vec!["Protocol".to_string()]);
    assert!(parse_output_descriptor("<source/>").is_err());
}
