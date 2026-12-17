//! Plugin descriptor loaders: `device_description.xml` (sources) and
//! `output_description.xml` (outputs) — descriptor grammar per cleanroom-spec/10 §7.2.
use crate::xml;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SourceDescriptor {
    pub name: String,
    pub vendor: String,
    pub supports_dynamic_sources: bool,
    pub source_categories: Vec<String>,
    pub library_name: String,
    pub library_version: String,
    pub supports_sdk: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OutputDescriptor {
    pub name: String,
    pub vendor: String,
    pub library_name: String,
    pub library_version: String,
    pub preset_parameters: Vec<String>,
    pub destination_parameters: Vec<String>,
}

fn find_child<'a>(node: &'a xml::Node, name: &str) -> Option<&'a xml::Node> {
    node.children.iter().find(|c| c.name == name)
}

pub fn parse_source_descriptor(src: &str) -> Result<SourceDescriptor, String> {
    let root = xml::parse(src)?;
    if root.name != "source" {
        return Err("root element is not <source>".into());
    }
    let mut d = SourceDescriptor {
        name: root.attr("name").unwrap_or("").to_string(),
        vendor: root.attr("vendor").unwrap_or("").to_string(),
        supports_dynamic_sources: root.attr("supports_dynamic_sources") == Some("true"),
        source_categories: root.attr("source_categories").unwrap_or("").split(',').filter(|s| !s.trim().is_empty()).map(|s| s.trim().to_string()).collect(),
        ..Default::default()
    };
    if let Some(lib) = find_child(&root, "library") {
        d.library_name = lib.attr("name").unwrap_or("").to_string();
        d.library_version = lib.attr("version").unwrap_or("").to_string();
        d.supports_sdk = lib.attr("supports_sdk").unwrap_or("").to_string();
    }
    Ok(d)
}

pub fn parse_output_descriptor(src: &str) -> Result<OutputDescriptor, String> {
    let root = xml::parse(src)?;
    if root.name != "output" {
        return Err("root element is not <output>".into());
    }
    let mut d = OutputDescriptor {
        name: root.attr("name").unwrap_or("").to_string(),
        vendor: root.attr("vendor").unwrap_or("").to_string(),
        ..Default::default()
    };
    if let Some(lib) = find_child(&root, "library") {
        d.library_name = lib.attr("name").unwrap_or("").to_string();
        d.library_version = lib.attr("version").unwrap_or("").to_string();
    }
    if let Some(p) = find_child(&root, "preset") {
        for par in p.children.iter().filter(|c| c.name == "parameter") {
            d.preset_parameters.push(par.attr("name").unwrap_or("").to_string());
        }
    }
    if let Some(dest) = find_child(&root, "destination") {
        for par in dest.children.iter().filter(|c| c.name == "parameter") {
            d.destination_parameters.push(par.attr("name").unwrap_or("").to_string());
        }
    }
    Ok(d)
}
