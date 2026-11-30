//! Draws a glyph avatar as an SVG with `dicebear-core` and the style of the glyph avatars of
//! Scylla. The web app draws its preview with `@dicebear/core`, the same style file and the same
//! options, so the two SVGs are the same.

use dicebear_core::{Avatar, Style};
use scylla_domain::platform::images::{GlyphAvatar, GlyphFill, GlyphPaint};
use serde_json::{json, Map, Value};

use crate::Error;

/// The style "Glyphs" of DiceBear 11 with no white base under the background, and the shape
/// `scylla`. The file is the same in scylla-web.
const STYLE: &str = include_str!("glyph_style.json");

/// The width and the height of the box of a shape, in the units of its own drawing.
const SHAPE_BOX: (f64, f64) = (54.32, 37.33);

/// The shapes that are one straight line: their box has no width or no height.
const LINE_SHAPES: [&str; 2] = ["variant05", "variant06"];

/// The start of the stroke of a shape that a gradient of the glyph paints.
const GRADIENT_STROKE: &str = "stroke=\"url(#glyph-color-";

/// Draws the SVG of a glyph avatar.
pub(crate) fn draw(avatar: &GlyphAvatar) -> Result<String, Error> {
    let style = Style::from_str(STYLE)
        .map_err(|error| Error::Internal(format!("the glyph style is not valid: {error}")))?;
    let drawn = Avatar::new(&style, options(avatar))
        .map_err(|error| Error::Internal(format!("the draw of a glyph avatar failed: {error}")))?;
    let svg = drawn.to_svg();
    let line =
        LINE_SHAPES.contains(&avatar.shape.as_str()) && avatar.glyph.fill != GlyphFill::Solid;
    let drawn = if line { line_gradient(svg) } else { None };
    Ok(drawn.unwrap_or_else(|| svg.to_owned()))
}

/// Gives the options of DiceBear for a glyph avatar: each value is explicit, and the colors keep
/// their order.
pub(super) fn options(avatar: &GlyphAvatar) -> Value {
    let mut options = Map::new();
    options.insert("shapeVariant".into(), json!([avatar.shape.as_str()]));
    paint(&mut options, "glyphColor", &avatar.glyph);
    paint(&mut options, "backgroundColor", &avatar.background);
    options.insert("flip".into(), json!(avatar.flip.as_str()));
    options.insert("rotate".into(), json!(avatar.rotate));
    options.insert("scale".into(), json!(f64::from(avatar.scale) / 100.0));
    Value::Object(options)
}

/// Adds the options of one paint, with the prefix of its part.
fn paint(options: &mut Map<String, Value>, part: &str, paint: &GlyphPaint) {
    let colors: Vec<&str> = paint.colors.iter().map(|color| color.as_str()).collect();
    options.insert(part.into(), json!(colors));
    options.insert(format!("{part}Fill"), json!([paint.fill.as_str()]));
    options.insert(format!("{part}FillStops"), json!(colors.len().max(2)));
    options.insert(format!("{part}Angle"), json!(paint.angle));
    options.insert(format!("{part}Order"), json!("fixed"));
}

/// Gives the stroke of a straight line a copy of the gradient of the glyph in the units of the
/// drawing, over the box that the shape has for all the others. A gradient in the units of the box
/// of a shape paints nothing on a line, because the box has no area. The web app does the same.
fn line_gradient(svg: &str) -> Option<String> {
    // Find the gradient of the stroke and its parts.
    let id = stroke_gradient(svg)?;
    let (kind, end, attributes, stops) = ["linear", "radial"]
        .into_iter()
        .find_map(|kind| gradient_of(svg, kind, id))?;

    // Make the copy in the units of the drawing, with its turn on the center of the box.
    let (width, height) = SHAPE_BOX;
    let (cx, cy) = (width / 2.0, height / 2.0);
    let space = if kind == "linear" {
        format!("x1=\"0\" y1=\"{cy}\" x2=\"{width}\" y2=\"{cy}\"")
    } else {
        format!("cx=\"{cx}\" cy=\"{cy}\" r=\"{}\"", width.max(height) / 2.0)
    };
    let turn = turn_on(attributes, cx, cy);
    let copy = format!(
        "<{kind}Gradient id=\"{id}-line\" gradientUnits=\"userSpaceOnUse\" {space}{turn}>{stops}</{kind}Gradient>"
    );

    // Put the copy after the gradient, and paint the stroke with it.
    let svg = format!("{}{copy}{}", &svg[..end], &svg[end..]);
    Some(svg.replacen(
        &format!("stroke=\"url(#{id})\""),
        &format!("stroke=\"url(#{id}-line)\""),
        1,
    ))
}

/// Gives the id of the gradient of the glyph that paints the stroke of the shape.
fn stroke_gradient(svg: &str) -> Option<&str> {
    let start = svg.find(GRADIENT_STROKE)? + "stroke=\"url(#".len();
    let id = &svg[start..start + svg[start..].find(")\"")?];
    let name = &id["glyph-color-".len()..];
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || char == '_' || char == '-');
    valid.then_some(id)
}

/// Finds the gradient element of a kind with an id: its kind, the end of the element, its
/// attributes after the id, and its stops.
fn gradient_of<'a>(
    svg: &'a str,
    kind: &'static str,
    id: &str,
) -> Option<(&'static str, usize, &'a str, &'a str)> {
    let head = format!("<{kind}Gradient id=\"{id}\"");
    let close = format!("</{kind}Gradient>");
    let start = svg.find(&head)?;
    let end = start + svg[start..].find(&close)? + close.len();
    let (attributes, stops) = svg[start + head.len()..end - close.len()].split_once('>')?;
    Some((kind, end, attributes, stops))
}

/// Moves the center of the first turn `rotate(<angle>, 0.5, 0.5)` of the attributes of a
/// gradient to a point in the units of the drawing.
fn turn_on(attributes: &str, cx: f64, cy: f64) -> String {
    for (index, _) in attributes.match_indices("rotate(") {
        let rest = &attributes[index + "rotate(".len()..];
        let length = rest
            .find(|char: char| !(char.is_ascii_digit() || char == '-' || char == '.'))
            .unwrap_or(rest.len());
        let (angle, tail) = rest.split_at(length);
        if let (false, Some(after)) = (angle.is_empty(), tail.strip_prefix(", 0.5, 0.5)")) {
            return format!("{}rotate({angle}, {cx}, {cy}){after}", &attributes[..index]);
        }
    }
    attributes.to_owned()
}
