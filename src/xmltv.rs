//! Port of telly's `internal/xmltv` structures with Go `encoding/xml`
//! unmarshal/marshal semantics.

use crate::gotime::GoTime;
use crate::goxml::{Element, Printer};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommonElement {
    pub lang: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Icon {
    pub source: String,
    pub width: i64,
    pub height: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub display_names: Vec<CommonElement>,
    pub icons: Vec<Icon>,
    pub urls: Vec<String>,
    pub id: String,
    pub lcn: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actor {
    pub role: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Credits {
    pub directors: Vec<String>,
    pub actors: Vec<Actor>,
    pub writers: Vec<String>,
    pub adapters: Vec<String>,
    pub producers: Vec<String>,
    pub composers: Vec<String>,
    pub editors: Vec<String>,
    pub presenters: Vec<String>,
    pub commentators: Vec<String>,
    pub guests: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Length {
    pub units: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EpisodeNum {
    pub system: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Video {
    pub present: String,
    pub colour: String,
    pub aspect: String,
    pub quality: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Audio {
    pub present: String,
    pub stereo: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviouslyShown {
    pub start: String,
    pub channel: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Subtitle {
    pub language: Option<CommonElement>,
    pub kind: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rating {
    pub value: String,
    pub icons: Vec<Icon>,
    pub system: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Review {
    pub value: String,
    pub kind: String,
    pub source: String,
    pub reviewer: String,
    pub lang: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programme {
    pub id: String,
    pub titles: Vec<CommonElement>,
    pub secondary_titles: Vec<CommonElement>,
    pub descriptions: Vec<CommonElement>,
    pub credits: Option<Credits>,
    /// Go `xmltv.Date`; `None` is the zero time.
    pub date: Option<GoTime>,
    pub categories: Vec<CommonElement>,
    pub keywords: Vec<CommonElement>,
    pub languages: Vec<CommonElement>,
    pub orig_languages: Vec<CommonElement>,
    pub length: Option<Length>,
    pub icons: Vec<Icon>,
    pub urls: Vec<String>,
    pub countries: Vec<CommonElement>,
    pub episode_nums: Vec<EpisodeNum>,
    pub video: Option<Video>,
    pub audio: Option<Audio>,
    pub previously_shown: Option<PreviouslyShown>,
    pub premiere: Option<CommonElement>,
    pub last_chance: Option<CommonElement>,
    pub new: bool,
    pub subtitles: Vec<Subtitle>,
    pub ratings: Vec<Rating>,
    pub star_ratings: Vec<Rating>,
    pub reviews: Vec<Review>,
    pub start: Option<GoTime>,
    pub stop: Option<GoTime>,
    pub pdc_start: Option<GoTime>,
    pub vps_start: Option<GoTime>,
    pub showview: String,
    pub videoplus: String,
    pub channel: String,
    pub clumpidx: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tv {
    pub channels: Vec<Channel>,
    pub programmes: Vec<Programme>,
}

type R<T> = Result<T, String>;

/// Go `strconv.ParseInt(strings.TrimSpace(s), 10, 64)` as used by `copyValue`.
fn int_value(s: &str) -> R<i64> {
    let t = crate::gofmt::trim_space(s);
    if t.is_empty() {
        return Ok(0);
    }
    crate::gofmt::go_atoi(t).ok_or_else(|| {
        let digits = t.trim_start_matches(['+', '-']);
        let why = if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            "value out of range"
        } else {
            "invalid syntax"
        };
        format!(
            "strconv.ParseInt: parsing {}: {why}",
            crate::gofmt::go_quote(t)
        )
    })
}

fn common(e: &Element) -> CommonElement {
    let mut c = CommonElement::default();
    for (k, v) in &e.attrs {
        if k == "lang" {
            c.lang = v.clone();
        }
    }
    c.value = e.text();
    c
}

fn common_into(c: &mut CommonElement, e: &Element) {
    for (k, v) in &e.attrs {
        if k == "lang" {
            c.lang = v.clone();
        }
    }
    c.value.push_str(&e.text());
}

fn icon(e: &Element) -> R<Icon> {
    let mut i = Icon::default();
    for (k, v) in &e.attrs {
        match k.as_str() {
            "src" => i.source = v.clone(),
            "width" => i.width = int_value(v)?,
            "height" => i.height = int_value(v)?,
            _ => {}
        }
    }
    Ok(i)
}

fn time_attr(v: &str) -> R<GoTime> {
    if v.starts_with('-') {
        return Ok(GoTime::zero());
    }
    GoTime::parse_xmltv(v)
}

fn date(e: &Element) -> R<Option<GoTime>> {
    let mut content = e.text();
    let mut year_only = content.len() == 4;
    if content.contains('|') {
        content = content.split('|').next().unwrap_or("").to_string();
        year_only = true;
    }
    let parsed = if year_only {
        GoTime::parse_year(&content)
    } else {
        GoTime::parse_date(&content)
    };
    match parsed {
        Ok(t) if t.is_zero() => Ok(None),
        Ok(t) => Ok(Some(t)),
        Err(_) => Err(format!(
            "the type Date field of {} is not a time, value is: {content}",
            e.name
        )),
    }
}

fn rating(e: &Element) -> R<Rating> {
    let mut r = Rating::default();
    for (k, v) in &e.attrs {
        if k == "system" {
            r.system = v.clone();
        }
    }
    for c in e.elems() {
        match c.name.as_str() {
            "value" => r.value = c.text(),
            "icon" => r.icons.push(icon(c)?),
            _ => {}
        }
    }
    Ok(r)
}

fn credits_into(cr: &mut Credits, e: &Element) {
    for c in e.elems() {
        let t = c.text();
        match c.name.as_str() {
            "director" => cr.directors.push(t),
            "actor" => cr.actors.push(Actor {
                role: c.attr("role").unwrap_or("").to_string(),
                value: t,
            }),
            "writer" => cr.writers.push(t),
            "adapter" => cr.adapters.push(t),
            "producer" => cr.producers.push(t),
            "composer" => cr.composers.push(t),
            "editor" => cr.editors.push(t),
            "presenter" => cr.presenters.push(t),
            "commentator" => cr.commentators.push(t),
            "guest" => cr.guests.push(t),
            _ => {}
        }
    }
}

fn programme(e: &Element) -> R<Programme> {
    let mut p = Programme::default();
    for (k, v) in &e.attrs {
        match k.as_str() {
            "id" => p.id = v.clone(),
            "start" => p.start = Some(time_attr(v)?),
            "stop" => p.stop = Some(time_attr(v)?),
            "pdc-start" => p.pdc_start = Some(time_attr(v)?),
            "vps-start" => p.vps_start = Some(time_attr(v)?),
            "showview" => p.showview = v.clone(),
            "videoplus" => p.videoplus = v.clone(),
            "channel" => p.channel = v.clone(),
            "clumpidx" => p.clumpidx = v.clone(),
            _ => {}
        }
    }
    for c in e.elems() {
        match c.name.as_str() {
            "title" => p.titles.push(common(c)),
            "sub-title" => p.secondary_titles.push(common(c)),
            "desc" => p.descriptions.push(common(c)),
            "credits" => credits_into(p.credits.get_or_insert_with(Credits::default), c),
            "date" => p.date = date(c)?,
            "category" => p.categories.push(common(c)),
            "keyword" => p.keywords.push(common(c)),
            "language" => p.languages.push(common(c)),
            "orig-language" => p.orig_languages.push(common(c)),
            "length" => {
                let l = p.length.get_or_insert_with(Length::default);
                if let Some(u) = c.attr("units") {
                    l.units = u.to_string();
                }
                l.value.push_str(&c.text());
            }
            "icon" => p.icons.push(icon(c)?),
            "url" => p.urls.push(c.text()),
            "country" => p.countries.push(common(c)),
            "episode-num" => p.episode_nums.push(EpisodeNum {
                system: c.attr("system").unwrap_or("").to_string(),
                value: c.text(),
            }),
            "video" => {
                let v = p.video.get_or_insert_with(Video::default);
                for f in c.elems() {
                    match f.name.as_str() {
                        "present" => v.present = f.text(),
                        "colour" => v.colour = f.text(),
                        "aspect" => v.aspect = f.text(),
                        "quality" => v.quality = f.text(),
                        _ => {}
                    }
                }
            }
            "audio" => {
                let a = p.audio.get_or_insert_with(Audio::default);
                for f in c.elems() {
                    match f.name.as_str() {
                        "present" => a.present = f.text(),
                        "stereo" => a.stereo = f.text(),
                        _ => {}
                    }
                }
            }
            "previously-shown" => {
                let ps = p
                    .previously_shown
                    .get_or_insert_with(PreviouslyShown::default);
                if let Some(v) = c.attr("start") {
                    ps.start = v.to_string();
                }
                if let Some(v) = c.attr("channel") {
                    ps.channel = v.to_string();
                }
            }
            "premiere" => common_into(p.premiere.get_or_insert_with(CommonElement::default), c),
            "last-chance" => {
                common_into(p.last_chance.get_or_insert_with(CommonElement::default), c)
            }
            "new" => p.new = true,
            "subtitles" => {
                let mut s = Subtitle {
                    kind: c.attr("type").unwrap_or("").to_string(),
                    language: None,
                };
                for f in c.elems() {
                    if f.name == "language" {
                        common_into(s.language.get_or_insert_with(CommonElement::default), f);
                    }
                }
                p.subtitles.push(s);
            }
            "rating" => p.ratings.push(rating(c)?),
            "star-rating" => p.star_ratings.push(rating(c)?),
            "review" => {
                let mut r = Review {
                    value: c.text(),
                    ..Default::default()
                };
                for f in c.elems() {
                    match f.name.as_str() {
                        "type" => r.kind = f.text(),
                        "source" => r.source = f.text(),
                        "reviewer" => r.reviewer = f.text(),
                        "lang" => r.lang = f.text(),
                        _ => {}
                    }
                }
                p.reviews.push(r);
            }
            _ => {}
        }
    }
    Ok(p)
}

fn channel(e: &Element) -> R<Channel> {
    let mut ch = Channel {
        id: e.attr("id").unwrap_or("").to_string(),
        ..Default::default()
    };
    for c in e.elems() {
        match c.name.as_str() {
            "display-name" => ch.display_names.push(common(c)),
            "icon" => ch.icons.push(icon(c)?),
            "url" => ch.urls.push(c.text()),
            "lcn" => ch.lcn = int_value(&c.text())?,
            _ => {}
        }
    }
    Ok(ch)
}

/// `xml.NewDecoder(file).Decode(new(xmltv.TV))`.
pub fn decode(data: &[u8]) -> R<Tv> {
    let root = crate::goxml::parse_document(data)?;
    if root.name != "tv" {
        return Err(format!(
            "expected element type <tv> but have <{}>",
            root.name
        ));
    }
    let mut tv = Tv::default();
    for c in root.elems() {
        match c.name.as_str() {
            "channel" => tv.channels.push(channel(c)?),
            "programme" => tv.programmes.push(programme(c)?),
            _ => {}
        }
    }
    Ok(tv)
}

fn w_common(p: &mut Printer, name: &str, c: &CommonElement) {
    if c.lang.is_empty() {
        p.start(name, &[]);
    } else {
        p.start(name, &[("lang", &c.lang)]);
    }
    p.text(&c.value);
    p.end(name);
}

fn w_icon(p: &mut Printer, i: &Icon) {
    let w = i.width.to_string();
    let h = i.height.to_string();
    let mut a: Vec<(&str, &str)> = vec![("src", &i.source)];
    if i.width != 0 {
        a.push(("width", &w));
    }
    if i.height != 0 {
        a.push(("height", &h));
    }
    p.start("icon", &a);
    p.end("icon");
}

fn w_rating(p: &mut Printer, name: &str, r: &Rating) {
    if r.system.is_empty() {
        p.start(name, &[]);
    } else {
        p.start(name, &[("system", &r.system)]);
    }
    p.leaf("value", &r.value);
    for i in &r.icons {
        w_icon(p, i);
    }
    p.end(name);
}

fn w_opt_leaf(p: &mut Printer, name: &str, v: &str) {
    if !v.is_empty() {
        p.leaf(name, v);
    }
}

/// Go would dereference a nil `*xmltv.Time` while marshalling a programme without start.
pub struct MissingStart;

fn w_programme(p: &mut Printer, pr: &Programme) -> Result<(), MissingStart> {
    let start = pr.start.ok_or(MissingStart)?.format_xmltv();
    let fmt = |t: &Option<GoTime>| t.map(|t| t.format_xmltv());
    let (stop, pdc, vps) = (fmt(&pr.stop), fmt(&pr.pdc_start), fmt(&pr.vps_start));
    let mut a: Vec<(&str, &str)> = Vec::new();
    if !pr.id.is_empty() {
        a.push(("id", &pr.id));
    }
    a.push(("start", &start));
    if let Some(s) = &stop {
        a.push(("stop", s));
    }
    if let Some(s) = &pdc {
        a.push(("pdc-start", s));
    }
    if let Some(s) = &vps {
        a.push(("vps-start", s));
    }
    if !pr.showview.is_empty() {
        a.push(("showview", &pr.showview));
    }
    if !pr.videoplus.is_empty() {
        a.push(("videoplus", &pr.videoplus));
    }
    a.push(("channel", &pr.channel));
    if !pr.clumpidx.is_empty() {
        a.push(("clumpidx", &pr.clumpidx));
    }
    p.start("programme", &a);
    for t in &pr.titles {
        w_common(p, "title", t);
    }
    for t in &pr.secondary_titles {
        w_common(p, "sub-title", t);
    }
    for t in &pr.descriptions {
        w_common(p, "desc", t);
    }
    if let Some(c) = &pr.credits {
        p.start("credits", &[]);
        let lists: [(&str, &Vec<String>); 1] = [("director", &c.directors)];
        for (n, l) in lists {
            for v in l {
                p.leaf(n, v);
            }
        }
        for a in &c.actors {
            if a.role.is_empty() {
                p.start("actor", &[]);
            } else {
                p.start("actor", &[("role", &a.role)]);
            }
            p.text(&a.value);
            p.end("actor");
        }
        for (n, l) in [
            ("writer", &c.writers),
            ("adapter", &c.adapters),
            ("producer", &c.producers),
            ("composer", &c.composers),
            ("editor", &c.editors),
            ("presenter", &c.presenters),
            ("commentator", &c.commentators),
            ("guest", &c.guests),
        ] {
            for v in l {
                p.leaf(n, v);
            }
        }
        p.end("credits");
    }
    if let Some(d) = &pr.date {
        p.leaf("date", &d.format_date());
    }
    for (n, l) in [
        ("category", &pr.categories),
        ("keyword", &pr.keywords),
        ("language", &pr.languages),
        ("orig-language", &pr.orig_languages),
    ] {
        for c in l {
            w_common(p, n, c);
        }
    }
    if let Some(l) = &pr.length {
        p.start("length", &[("units", &l.units)]);
        p.text(&l.value);
        p.end("length");
    }
    for i in &pr.icons {
        w_icon(p, i);
    }
    for u in &pr.urls {
        p.leaf("url", u);
    }
    for c in &pr.countries {
        w_common(p, "country", c);
    }
    for e in &pr.episode_nums {
        if e.system.is_empty() {
            p.start("episode-num", &[]);
        } else {
            p.start("episode-num", &[("system", &e.system)]);
        }
        p.text(&e.value);
        p.end("episode-num");
    }
    if let Some(v) = &pr.video {
        p.start("video", &[]);
        w_opt_leaf(p, "present", &v.present);
        w_opt_leaf(p, "colour", &v.colour);
        w_opt_leaf(p, "aspect", &v.aspect);
        w_opt_leaf(p, "quality", &v.quality);
        p.end("video");
    }
    if let Some(v) = &pr.audio {
        p.start("audio", &[]);
        w_opt_leaf(p, "present", &v.present);
        w_opt_leaf(p, "stereo", &v.stereo);
        p.end("audio");
    }
    if let Some(ps) = &pr.previously_shown {
        let mut a: Vec<(&str, &str)> = Vec::new();
        if !ps.start.is_empty() {
            a.push(("start", &ps.start));
        }
        if !ps.channel.is_empty() {
            a.push(("channel", &ps.channel));
        }
        p.start("previously-shown", &a);
        p.end("previously-shown");
    }
    if let Some(c) = &pr.premiere {
        w_common(p, "premiere", c);
    }
    if let Some(c) = &pr.last_chance {
        w_common(p, "last-chance", c);
    }
    if pr.new {
        p.start("new", &[]);
        p.end("new");
    }
    for s in &pr.subtitles {
        if s.kind.is_empty() {
            p.start("subtitles", &[]);
        } else {
            p.start("subtitles", &[("type", &s.kind)]);
        }
        if let Some(l) = &s.language {
            w_common(p, "language", l);
        }
        p.end("subtitles");
    }
    for r in &pr.ratings {
        w_rating(p, "rating", r);
    }
    for r in &pr.star_ratings {
        w_rating(p, "star-rating", r);
    }
    for r in &pr.reviews {
        p.start("review", &[]);
        p.text(&r.value);
        p.leaf("type", &r.kind);
        w_opt_leaf(p, "source", &r.source);
        w_opt_leaf(p, "reviewer", &r.reviewer);
        w_opt_leaf(p, "lang", &r.lang);
        p.end("review");
    }
    p.end("programme");
    Ok(())
}

pub fn w_channel(p: &mut Printer, c: &Channel) {
    p.start("channel", &[("id", &c.id)]);
    for d in &c.display_names {
        w_common(p, "display-name", d);
    }
    for i in &c.icons {
        w_icon(p, i);
    }
    for u in &c.urls {
        p.leaf("url", u);
    }
    p.leaf("lcn", &c.lcn.to_string());
    p.end("channel");
}

/// `xml.MarshalIndent(tv, "", "\t")` for a TV with only the generator attributes set.
pub fn marshal_indent(
    generator_name: &str,
    generator_url: &str,
    tv: &Tv,
) -> Result<String, MissingStart> {
    let mut p = Printer::new("\t");
    let mut a: Vec<(&str, &str)> = Vec::new();
    if !generator_name.is_empty() {
        a.push(("generator-info-name", generator_name));
    }
    if !generator_url.is_empty() {
        a.push(("generator-info-url", generator_url));
    }
    p.start("tv", &a);
    for c in &tv.channels {
        w_channel(&mut p, c);
    }
    for pr in &tv.programmes {
        w_programme(&mut p, pr)?;
    }
    p.end("tv");
    Ok(p.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_and_marshal_quirks() {
        let src = br#"<tv><channel id="a"><display-name lang="de">A &amp; B</display-name><icon src="x" width="10"/><lcn> 7 </lcn></channel>
<programme start="20261205200000 +0000" stop="-0001" channel="a"><title>T</title><date>2020|2021</date><new/>
<review type="text">Gut</review><rating><value>12</value></rating></programme></tv>"#;
        let tv = decode(src).unwrap();
        assert_eq!(tv.channels[0].lcn, 7);
        let out = marshal_indent("telly ", "u", &tv).ok().unwrap();
        assert!(out.contains("<display-name lang=\"de\">A &amp; B</display-name>"));
        assert!(out.contains("<icon src=\"x\" width=\"10\"></icon>"));
        assert!(out.contains("stop=\"00010101000000 +0000\""));
        assert!(out.contains("<date>20200101</date>"));
        assert!(out.contains("<new></new>"));
        assert!(out.contains("<review>Gut\n\t\t\t<type></type>\n\t\t</review>"));
    }

    #[test]
    fn decode_errors() {
        assert_eq!(
            decode(b"<x/>").unwrap_err(),
            "expected element type <tv> but have <x>"
        );
        assert_eq!(
            decode(b"<tv><programme><date>abc</date></programme></tv>").unwrap_err(),
            "the type Date field of date is not a time, value is: abc"
        );
        assert!(
            decode(b"<tv><channel><lcn>x</lcn></channel></tv>")
                .unwrap_err()
                .contains("invalid syntax")
        );
        assert!(decode(b"<tv><programme start=\"2026\"/></tv>").is_err());
        let tv = decode(b"<tv><programme channel=\"a\"/></tv>").unwrap();
        assert!(marshal_indent("", "", &tv).is_err());
    }
}
