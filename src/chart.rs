//! Charts drawn on the server: bars, stacked bars and calendars in HTML and CSS, lines in SVG
//! without text, so labels stay readable on a phone and the pages need no script. Every chart
//! has a tooltip on each mark, a legend when it shows two series or more, and its figures in a
//! table under it.
//!
//! Colors are set in CSS (`--c1` … `--c7`, `--c0` for "Other", `--in-bar` and `--out-bar`), as
//! a categorical palette checked for color-blind readers in light and dark mode; `light-dark()`
//! picks the one of the theme.

use crate::util::{esc, money};
use chrono::{Datelike, Duration, NaiveDate};

pub const CSS: &str = "
:root{--c1:light-dark(#2a78d6,#3987e5);--c2:light-dark(#eb6834,#d95926);--c3:light-dark(#1baf7a,#199e70);
--c4:light-dark(#eda100,#c98500);--c5:light-dark(#e87ba4,#d55181);--c6:#008300;--c7:light-dark(#6250d6,#9085e9);
--c0:light-dark(#9aa5b1,#5d6b7a);--in-bar:var(--c3);--out-bar:var(--c1);--h0:light-dark(#e4e9ef,#222c38);
--h1:light-dark(#cde2fb,#184f95);--h2:light-dark(#86b6ef,#256abf);--h3:#3987e5;--h4:light-dark(#1c5cab,#6da7ec);
--h5:light-dark(#0d366b,#b7d3f6)}
.k0{background:var(--c0)}.k1{background:var(--c1)}.k2{background:var(--c2)}.k3{background:var(--c3)}
.k4{background:var(--c4)}.k5{background:var(--c5)}.k6{background:var(--c6)}.k7{background:var(--c7)}
.kin{background:var(--in-bar)}.kout{background:var(--out-bar)}.knet{background:var(--ink)}
svg .k1{stroke:var(--c1)}svg .k2{stroke:var(--c2)}svg .k3{stroke:var(--c3)}svg .k4{stroke:var(--c4)}
svg .k5{stroke:var(--c5)}svg .k6{stroke:var(--c6)}svg .k7{stroke:var(--c7)}svg .k0{stroke:var(--c0)}svg .kmut{stroke:var(--mut)}
svg [class^=k]{background:none}
.chart{margin:4px 0 0}
.plot{position:relative;margin:6px 0 0 46px}
.gl{position:absolute;left:0;right:0;border-top:1px solid var(--line)}
.gl.zero{border-top-color:var(--mut)}
.gl span{position:absolute;right:100%;margin-right:7px;transform:translateY(-50%);font-size:11px;color:var(--mut);
white-space:nowrap}
.cols{position:absolute;inset:0;display:flex;gap:5px}
.cols>div{flex:1;position:relative;min-width:0;display:flex;flex-direction:column-reverse}
.cols>div:hover{background:rgba(127,127,127,.08)}
.cols i{display:block;flex:none;width:min(72%,38px);margin:0 auto;border-top:2px solid var(--panel)}
.cols i:last-of-type{border-radius:4px 4px 0 0;border-top:0}
.cols .v{position:absolute;left:50%;transform:translate(-50%,-100%);font-size:11px;font-weight:600;white-space:nowrap;
margin-top:-3px}
.cols.div>div{display:block}
.cols.div i{position:absolute;left:14%;right:14%;width:auto;max-width:none;border:0}
.cols.div i.kin{border-radius:4px 4px 0 0}.cols.div i.kout{border-radius:0 0 4px 4px}
.cols.div b{position:absolute;left:6%;right:6%;height:2px;background:var(--ink)}
.xl{display:flex;gap:5px;margin:6px 0 0 46px}.xl span{flex:1;min-width:0;text-align:center;font-size:11px;
color:var(--mut);white-space:nowrap;overflow:visible}
.legend{display:flex;flex-wrap:wrap;gap:4px 16px;margin:12px 0 0;font-size:13px;color:var(--mut)}
.legend span{display:inline-flex;align-items:center;gap:6px}.legend i{width:11px;height:11px;border-radius:3px;display:block}
.legend i.line{height:3px;border-radius:2px}
.lines{position:absolute;inset:0;width:100%;height:100%;overflow:visible}
.lines polyline{fill:none;stroke-width:2.5;vector-effect:non-scaling-stroke;stroke-linejoin:round;stroke-linecap:round}
.lines polyline.dash{stroke-dasharray:5 4;stroke-width:2}
.lines polygon.area{fill:var(--c1);fill-opacity:.13;stroke:none}
.cols b.was{position:absolute;left:8%;right:8%;height:2px;background:var(--ink);border-radius:1px}
.dots{position:absolute;inset:0}
.dots b{position:absolute;width:24px;height:24px;transform:translate(-50%,50%);border-radius:50%}
.dots b::after{content:'';position:absolute;inset:7px;border-radius:50%;background:var(--c1);box-shadow:0 0 0 2px var(--panel)}
.dots b:hover::after{inset:5px}
.dots .v{position:absolute;bottom:100%;left:50%;transform:translateX(-50%);font-size:12px;font-weight:650;white-space:nowrap}
.dots .v.end{left:auto;right:6px;transform:none}
.donut{display:grid;grid-template-columns:minmax(120px,170px) 1fr;gap:16px 28px;align-items:center}
.donut .ring{position:relative}.donut svg{width:100%;height:auto;display:block}
.donut circle{fill:none;stroke-width:5.4}.donut circle:hover{stroke-width:6.6}
.donut .mid{position:absolute;inset:0;display:flex;flex-direction:column;align-items:center;justify-content:center;
text-align:center;pointer-events:none}.donut .mid b{font-size:21px;line-height:1.1}.donut .mid span{font-size:12px;color:var(--mut)}
.dl{display:grid;grid-template-columns:11px minmax(0,1fr) auto;gap:10px;align-items:center;padding:7px 0;
border-bottom:1px solid var(--line)}.dl:last-child{border-bottom:0}.dl i{width:11px;height:11px;border-radius:3px}
.dl .lab{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.dl .n small{display:inline-block;min-width:3.2em;
color:var(--mut);font-size:12px;text-align:right}
.spark{width:96px;height:26px;display:block}.spark polyline{fill:none;stroke:var(--bar);stroke-width:1.6;
vector-effect:non-scaling-stroke;stroke-linejoin:round}
.hb2{display:grid;grid-template-columns:minmax(90px,38%) 1fr auto;gap:4px 12px;align-items:center;padding:5px 0}
.hb2 .track{position:relative;height:14px}.hb2 .track i{position:absolute;left:0;top:1px;height:12px;
background:var(--bar);border-radius:0 4px 4px 0;min-width:3px}
.hb2 .track b{position:absolute;top:-2px;width:2px;height:18px;background:var(--ink);margin-left:-1px}
.hb2 .lab{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.hb2 .n small{display:block;font-size:12px;color:var(--mut)}
.cal{display:flex;gap:6px;overflow-x:auto;padding-bottom:4px}
.cal .days{display:grid;grid-template-rows:14px repeat(7,13px);gap:3px;font-size:10px;color:var(--mut)}
.cal .wk{display:grid;grid-template-rows:14px repeat(7,13px);gap:3px}
.cal .wk i{width:13px;height:13px;border-radius:3px;background:var(--h0);display:block}
.cal .wk span{font-size:10px;color:var(--mut);white-space:nowrap;width:13px;overflow:visible}
.cal .wk i.l1,.scale i.l1{background:var(--h1)}.cal .wk i.l2,.scale i.l2{background:var(--h2)}
.cal .wk i.l3,.scale i.l3{background:var(--h3)}.cal .wk i.l4,.scale i.l4{background:var(--h4)}
.cal .wk i.l5,.scale i.l5{background:var(--h5)}.cal .wk i.out{visibility:hidden}
.scale{display:flex;align-items:center;gap:3px;font-size:12px;color:var(--mut);margin-top:10px}
.scale i{width:13px;height:13px;border-radius:3px;display:block}
.tl .days,.tl .xs{display:grid;grid-template-columns:repeat(var(--n),1fr)}
.tl .days{height:56px;border-bottom:1px solid var(--mut)}
.tl .days>div{display:flex;flex-direction:column-reverse;align-items:center;gap:3px;padding:0 0 4px;position:relative}
.tl .days>div.wk{border-left:1px dashed var(--line)}.tl .days>div:hover{background:rgba(127,127,127,.08)}
.tl .days i{width:10px;height:10px;border-radius:50%;background:var(--out-bar);display:block;flex:none}
.tl .days .v{font-size:11px;font-weight:600;white-space:nowrap}
.tl .xs span{font-size:11px;color:var(--mut);white-space:nowrap;padding:5px 0 0 3px}
@media (max-width:620px){.donut{grid-template-columns:1fr}.donut .ring{max-width:190px;margin:0 auto}.cols,.xl{gap:2px}.cols .v{font-size:10px}.tl .days i{width:7px;height:7px}}
";

/// A named row of values, one per x label.
pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
}

/// $950, $1.2k, $12k.
pub fn short(x: f64) -> String {
    let sign = if x < 0.0 { "-" } else { "" };
    let a = x.abs();
    if a >= 10_000.0 {
        format!("{sign}${:.0}k", a / 1000.0)
    } else if a >= 1000.0 {
        format!("{sign}${:.1}k", a / 1000.0)
    } else {
        format!("{sign}${a:.0}")
    }
}

/// A round top for a scale reaching MAX, and the step between its gridlines (about four).
pub fn scale(max: f64) -> (f64, f64) {
    if max <= 0.0 || !max.is_finite() {
        return (1.0, 1.0);
    }
    let raw = max / 4.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .iter()
        .map(|m| m * mag)
        .find(|s| s * 4.0 >= max)
        .unwrap_or(10.0 * mag);
    ((max / step).ceil() * step, step)
}

fn pct(v: f64, of: f64) -> f64 {
    if of <= 0.0 {
        0.0
    } else {
        (100.0 * v / of).clamp(-100.0, 100.0)
    }
}

/// Gridlines with their amounts, from -BELOW to ABOVE, STEP apart.
fn grid(above: f64, below: f64, step: f64) -> String {
    let total = above + below;
    let mut out = String::new();
    let mut v = -below;
    while v <= above + step * 0.001 {
        out += &format!(
            "<div class='gl{}' style='bottom:{:.2}%'><span>{}</span></div>",
            if v.abs() < step * 0.001 && below > 0.0 {
                " zero"
            } else {
                ""
            },
            pct(v + below, total),
            esc(&short(v.abs()))
        );
        v += step;
    }
    out
}

/// The x labels: all of them up to 13, else every other one.
fn x_labels(labels: &[(String, String)]) -> String {
    let every = if labels.len() > 13 { 2 } else { 1 };
    let spans: String = labels
        .iter()
        .enumerate()
        .map(|(i, (s, _))| {
            let shown = if (labels.len() - 1 - i).is_multiple_of(every) {
                s.as_str()
            } else {
                ""
            };
            format!("<span>{}</span>", esc(shown))
        })
        .collect();
    format!("<div class=xl aria-hidden=true>{spans}</div>")
}

fn legend(items: &[(&str, &str)]) -> String {
    let spans: String = items
        .iter()
        .map(|(class, name)| format!("<span><i class='{class}'></i>{}</span>", esc(name)))
        .collect();
    format!("<div class=legend>{spans}</div>")
}

/// The figures of a chart: a row for each x label, a column for each series.
fn table(labels: &[(String, String)], series: &[(&str, &[f64])]) -> String {
    let head: String = series
        .iter()
        .map(|(n, _)| format!("<th class=n>{}</th>", esc(n)))
        .collect();
    let rows: String = labels
        .iter()
        .enumerate()
        .map(|(i, (_, long))| {
            let cells: String = series
                .iter()
                .map(|(_, v)| format!("<td class=n>{}</td>", esc(&money(v.get(i).copied(), false))))
                .collect();
            format!("<tr><td>{}</td>{cells}</tr>", esc(long))
        })
        .collect();
    format!(
        "<details><summary>Show as a table</summary><div class=wrap><table><tr><th></th>{head}</tr>{rows}</table>\
         </div></details>"
    )
}

/// One series as columns, labeled at the highest and the last; LABELS are (short, long).
pub fn columns(labels: &[(String, String)], values: &[f64], name: &str, height: u32) -> String {
    columns_vs(labels, values, name, None, height)
}

/// One series as columns, as `columns`, with a mark on each at the value of BEFORE (its name,
/// and a value for each label), such as the same month a year before.
pub fn columns_vs(
    labels: &[(String, String)],
    values: &[f64],
    name: &str,
    before: Option<(&str, &[f64])>,
    height: u32,
) -> String {
    let was = |i: usize| before.and_then(|(_, b)| b.get(i).copied()).unwrap_or(0.0);
    let max = values
        .iter()
        .copied()
        .chain((0..values.len()).map(was))
        .fold(0.0, f64::max);
    if max <= 0.0 {
        return "<p class=mut>Nothing to show for these months yet.</p>".into();
    }
    let (top, step) = scale(max);
    let peak = values.iter().position(|v| *v == max).unwrap_or(0);
    let cols: String = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let label = if (i == peak || i + 1 == values.len()) && *v > 0.0 {
                format!(
                    "<span class=v style='bottom:{:.2}%'>{}</span>",
                    pct(*v, top),
                    esc(&short(*v))
                )
            } else {
                String::new()
            };
            let mut tip = format!("{}: {}", labels[i].1, money(Some(*v), false));
            let mark = match before {
                Some((b, _)) if was(i) > 0.0 => {
                    tip += &format!("\n{b}: {}", money(Some(was(i)), false));
                    format!("<b class=was style='bottom:{:.2}%'></b>", pct(was(i), top))
                }
                _ => String::new(),
            };
            format!(
                "<div title='{}'><i class=kout style='height:{:.2}%'></i>{mark}{label}</div>",
                esc(&tip),
                pct(v.max(0.0), top)
            )
        })
        .collect();
    let (keys, figures) = match before {
        Some((b, past)) => (
            legend(&[("kout", name), ("knet line", b)]),
            table(labels, &[(name, values), (b, past)]),
        ),
        None => (String::new(), table(labels, &[(name, values)])),
    };
    format!(
        "<div class=chart role=img aria-label='{}'><div class=plot style='height:{height}px'>{}<div class=cols>{cols}</div>\
         </div>{}{keys}{figures}</div>",
        esc(name),
        grid(top, 0.0, step),
        x_labels(labels)
    )
}

/// Several series stacked in columns (the first at the bottom), with the total on the last
/// column, a legend, and a table.
pub fn stacked(labels: &[(String, String)], series: &[Series], height: u32) -> String {
    let totals: Vec<f64> = (0..labels.len())
        .map(|i| {
            series
                .iter()
                .map(|s| s.values.get(i).copied().unwrap_or(0.0).max(0.0))
                .sum()
        })
        .collect();
    let max = totals.iter().copied().fold(0.0, f64::max);
    if max <= 0.0 || series.is_empty() {
        return "<p class=mut>Nothing to show for these months yet.</p>".into();
    }
    let (top, step) = scale(max);
    let class = |k: usize, s: &Series| {
        if s.name == "Other" {
            "k0".to_string()
        } else {
            format!("k{}", k % 7 + 1)
        }
    };
    let cols: String = (0..labels.len())
        .map(|i| {
            let mut tip = vec![format!(
                "{}: {}",
                labels[i].1,
                money(Some(totals[i]), false)
            )];
            let mut segs = String::new();
            for (k, s) in series.iter().enumerate() {
                let v = s.values.get(i).copied().unwrap_or(0.0).max(0.0);
                if v > 0.0 {
                    segs += &format!(
                        "<i class={} style='height:{:.2}%'></i>",
                        class(k, s),
                        pct(v, top)
                    );
                    tip.push(format!("{} {}", s.name, money(Some(v), false)));
                }
            }
            let label = if i + 1 == labels.len() && totals[i] > 0.0 {
                format!(
                    "<span class=v style='bottom:{:.2}%'>{}</span>",
                    pct(totals[i], top),
                    esc(&short(totals[i]))
                )
            } else {
                String::new()
            };
            format!("<div title='{}'>{segs}{label}</div>", esc(&tip.join("\n")))
        })
        .collect();
    let keys: Vec<(String, &str)> = series
        .iter()
        .enumerate()
        .map(|(k, s)| (class(k, s), s.name.as_str()))
        .collect();
    let keys: Vec<(&str, &str)> = keys.iter().map(|(c, n)| (c.as_str(), *n)).collect();
    let mut cols_table: Vec<(&str, &[f64])> = series
        .iter()
        .map(|s| (s.name.as_str(), s.values.as_slice()))
        .collect();
    cols_table.push(("Total", &totals));
    format!(
        "<div class=chart role=img aria-label='Stacked by category'><div class=plot style='height:{height}px'>{}\
         <div class=cols>{cols}</div></div>{}{}{}</div>",
        grid(top, 0.0, step),
        x_labels(labels),
        legend(&keys),
        table(labels, &cols_table)
    )
}

/// Money in above the line and money out below it, for each label, with a mark at what was
/// left over (in minus out), which NET names.
pub fn in_out(
    labels: &[(String, String)],
    came: &[f64],
    went: &[f64],
    net: &str,
    height: u32,
) -> String {
    let up_max = came.iter().copied().fold(0.0, f64::max);
    let down_max = went.iter().copied().fold(0.0, f64::max);
    let left: Vec<f64> = (0..labels.len())
        .map(|i| came.get(i).unwrap_or(&0.0) - went.get(i).unwrap_or(&0.0))
        .collect();
    if up_max <= 0.0 && down_max <= 0.0 {
        return "<p class=mut>Nothing to show for these months yet.</p>".into();
    }
    let (_, step) = scale(up_max.max(down_max));
    let up = ((up_max / step).ceil() * step).max(step);
    let down = ((down_max / step).ceil() * step).max(step);
    let total = up + down;
    let zero = pct(down, total);
    let cols: String = (0..labels.len())
        .map(|i| {
            let (c, w, l) = (came[i].max(0.0), went[i].max(0.0), left[i]);
            format!(
                "<div title='{}\nIn {}\nOut {}\n{net} {}'><i class=kin style='bottom:{zero:.2}%;height:{:.2}%'></i>\
                 <i class=kout style='top:{:.2}%;height:{:.2}%'></i><b style='bottom:{:.2}%'></b></div>",
                esc(&labels[i].1),
                esc(&money(Some(c), false)),
                esc(&money(Some(w), false)),
                esc(&money(Some(l), false)),
                pct(c, total),
                100.0 - zero,
                pct(w, total),
                (zero + pct(l, total)).clamp(0.0, 100.0) - 0.4
            )
        })
        .collect();
    format!(
        "<div class=chart role=img aria-label='Money in and out'><div class=plot style='height:{height}px'>{}\
         <div class='cols div'>{cols}</div></div>{}{}{}</div>",
        grid(up, down, step),
        x_labels(labels),
        legend(&[
            ("kin", "Money in"),
            ("kout", "Money out"),
            ("knet line", net)
        ]),
        table(labels, &[("In", came), ("Out", went), (net, &left)])
    )
}

/// Lines over the same X positions (each series as many values as the longest); the first
/// solid, the others dashed and muted. X_LABELS are (position, text) shown under the plot.
pub fn lines(series: &[Series], x_labels: &[(usize, String)], height: u32) -> String {
    let n = series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    let max = series
        .iter()
        .flat_map(|s| s.values.iter())
        .copied()
        .fold(0.0, f64::max);
    if n < 2 || max <= 0.0 {
        return "<p class=mut>Not enough to draw yet.</p>".into();
    }
    let (top, step) = scale(max);
    let mut svg = String::new();
    for (k, s) in series.iter().enumerate() {
        let pts: String = s
            .values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                format!(
                    "{:.2},{:.2} ",
                    100.0 * i as f64 / (n - 1) as f64,
                    100.0 - pct(*v, top)
                )
            })
            .collect();
        svg += &format!(
            "<polyline class='{}' points='{pts}'><title>{}</title></polyline>",
            if k == 0 { "k1" } else { "kmut dash" },
            esc(&s.name)
        );
    }
    let mut xl = String::new();
    for (pos, text) in x_labels {
        xl += &format!(
            "<span style='position:absolute;left:{:.2}%;transform:translateX(-50%)'>{}</span>",
            100.0 * *pos as f64 / (n - 1) as f64,
            esc(text)
        );
    }
    let keys: Vec<(&str, &str)> = series
        .iter()
        .enumerate()
        .map(|(k, s)| (if k == 0 { "k1 line" } else { "k0 line" }, s.name.as_str()))
        .collect();
    format!(
        "<div class=chart role=img aria-label='Lines'><div class=plot style='height:{height}px'>{}\
         <svg class=lines viewBox='0 0 100 100' preserveAspectRatio=none aria-hidden=true>{svg}</svg></div>\
         <div class=xl style='position:relative;height:16px;display:block'>{xl}</div>{}</div>",
        grid(top, 0.0, step),
        legend(&keys)
    )
}

/// A small line of VALUES from 0, for a table cell.
pub fn spark(values: &[f64]) -> String {
    let max = values.iter().copied().fold(0.0, f64::max);
    spark_in(values, 0.0, max)
}

/// A small line of VALUES from the lowest to the highest, for a table cell: for prices, whose
/// changes are small next to the prices themselves.
pub fn spark_span(values: &[f64]) -> String {
    let lo = values.iter().copied().fold(f64::MAX, f64::min);
    let hi = values.iter().copied().fold(0.0, f64::max);
    // a line in the middle when nothing changed
    let pad = if hi - lo < 1e-9 { hi.max(1.0) } else { 0.0 };
    spark_in(values, lo - pad, hi + pad)
}

fn spark_in(values: &[f64], lo: f64, hi: f64) -> String {
    if values.len() < 2 || hi <= 0.0 || hi <= lo {
        return String::new();
    }
    let pts: String = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            format!(
                "{:.2},{:.2} ",
                100.0 * i as f64 / (values.len() - 1) as f64,
                96.0 - 92.0 * (v.max(lo) - lo) / (hi - lo)
            )
        })
        .collect();
    format!(
        "<svg class=spark viewBox='0 0 100 100' preserveAspectRatio=none aria-hidden=true><polyline points='{pts}'/></svg>"
    )
}

/// A horizontal bar: its label, value, an optional mark to compare with (such as an average),
/// an optional link, and a note under the value.
pub struct Bar {
    pub label: String,
    pub value: f64,
    pub mark: Option<f64>,
    pub href: Option<String>,
    pub note: Option<String>,
}

/// Horizontal bars, longest first as given; MARK names what the marks are, for the legend.
pub fn bars(rows: &[Bar], mark: Option<&str>) -> String {
    let max = rows
        .iter()
        .map(|r| r.value.max(r.mark.unwrap_or(0.0)))
        .fold(0.0, f64::max);
    if max <= 0.0 {
        return "<p class=mut>Nothing to show yet.</p>".into();
    }
    let mut out = String::new();
    for r in rows.iter().filter(|r| r.value > 0.0 || r.mark.is_some()) {
        let label = match &r.href {
            Some(h) => format!("<a href='{}'>{}</a>", esc(h), esc(&r.label)),
            None => esc(&r.label),
        };
        let tick = r
            .mark
            .map(|m| {
                format!(
                    "<b style='left:{:.2}%' title='{}'></b>",
                    pct(m, max),
                    esc(&money(Some(m), false))
                )
            })
            .unwrap_or_default();
        out += &format!(
            "<div class=hb2 title='{}: {}'><span class=lab>{label}</span><span class=track><i style='width:{:.2}%'></i>{tick}\
             </span><span class=n>{}{}</span></div>",
            esc(&r.label),
            esc(&money(Some(r.value), false)),
            pct(r.value.max(0.0), max),
            esc(&money(Some(r.value), false)),
            r.note
                .as_ref()
                .map(|n| format!("<small>{}</small>", esc(n)))
                .unwrap_or_default()
        );
    }
    if let Some(m) = mark {
        out += &format!(
            "<div class=legend><span><i class='knet line' style='width:3px;height:13px'></i>{}</span></div>",
            esc(m)
        );
    }
    out
}

/// Daily amounts as a calendar from FIRST to LAST (a column a week, Sunday on top), darker for
/// more; days without any are pale.
pub fn calendar(
    days: &std::collections::HashMap<NaiveDate, f64>,
    first: NaiveDate,
    last: NaiveDate,
) -> String {
    let start = first - Duration::days(first.weekday().num_days_from_sunday() as i64);
    let mut values: Vec<f64> = days
        .iter()
        .filter(|(d, v)| **d >= first && **d <= last && **v > 0.0)
        .map(|(_, v)| *v)
        .collect();
    values.sort_by(f64::total_cmp);
    // five steps, each holding about a fifth of the days with spending
    let cut = |q: f64| -> f64 {
        if values.is_empty() {
            0.0
        } else {
            values[((values.len() - 1) as f64 * q).round() as usize]
        }
    };
    let cuts = [cut(0.2), cut(0.4), cut(0.6), cut(0.8)];
    let level = |v: f64| -> usize {
        if v <= 0.0 {
            0
        } else {
            1 + cuts.iter().filter(|c| v > **c).count()
        }
    };
    let mut weeks = String::new();
    let mut d = start;
    while d <= last {
        let label = (0..7)
            .map(|k| d + Duration::days(k))
            .find(|x| x.day() == 1 && *x >= first && *x <= last)
            .map(|x| x.format("%b").to_string())
            .unwrap_or_default();
        let mut cells = format!("<span>{}</span>", esc(&label));
        for k in 0..7 {
            let day = d + Duration::days(k);
            if day < first || day > last {
                cells += "<i class=out></i>";
                continue;
            }
            let v = days.get(&day).copied().unwrap_or(0.0);
            let l = level(v);
            cells += &format!(
                "<i class={} title='{}: {}'></i>",
                if l == 0 {
                    "l0".to_string()
                } else {
                    format!("l{l}")
                },
                esc(&day.format("%a, %b %-d").to_string()),
                esc(&money(Some(v), false))
            );
        }
        weeks += &format!("<div class=wk>{cells}</div>");
        d += Duration::days(7);
    }
    let names = "<div class=days><span></span><span>Sun</span><span></span><span>Tue</span><span></span>\
                 <span>Thu</span><span></span><span>Sat</span></div>";
    let steps: String = (1..=5)
        .map(|l| {
            let tip = match l {
                1 => format!("up to {}", short(cuts[0])),
                5 => format!("over {}", short(cuts[3])),
                _ => format!("{} to {}", short(cuts[l - 2]), short(cuts[l - 1])),
            };
            format!("<i class=l{l} title='{}'></i>", esc(&tip))
        })
        .collect();
    format!(
        "<div class=cal role=img aria-label='Spending each day'>{names}{weeks}</div>\
         <div class=scale><span>None</span><i style='background:var(--h0)'></i><span style='margin-left:8px'>Less</span>\
         {steps}<span>More (over {})</span></div>",
        esc(&short(cuts[3]))
    )
}

/// Charges on the days from FIRST to LAST: a dot for each charge on its day, the day's charges
/// in its tooltip, the day with the most to pay labeled, and a label at the start of each week.
/// ITEMS are (day, name, amount).
pub fn timeline(first: NaiveDate, last: NaiveDate, items: &[(NaiveDate, String, f64)]) -> String {
    let n = (last - first).num_days().max(0) + 1;
    let total = |d: NaiveDate| -> f64 {
        items
            .iter()
            .filter(|(w, ..)| *w == d)
            .map(|(.., v)| v)
            .sum()
    };
    let top = (0..n)
        .map(|i| first + Duration::days(i))
        .max_by(|a, b| total(*a).total_cmp(&total(*b)))
        .filter(|d| total(*d) > 0.0);
    let days: String = (0..n)
        .map(|i| {
            let d = first + Duration::days(i);
            let here: Vec<&(NaiveDate, String, f64)> =
                items.iter().filter(|(w, ..)| *w == d).collect();
            let dots = "<i></i>".repeat(here.len());
            let label = if Some(d) == top {
                format!("<span class=v>{}</span>", esc(&short(total(d))))
            } else {
                String::new()
            };
            let title = if here.is_empty() {
                d.format("%a, %b %-d: nothing due").to_string()
            } else {
                format!(
                    "{}: {}",
                    d.format("%a, %b %-d"),
                    here.iter()
                        .map(|(_, name, v)| format!("{name} {}", money(Some(*v), false)))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            format!(
                "<div{} title='{}'>{dots}{label}</div>",
                if i % 7 == 0 { " class=wk" } else { "" },
                esc(&title)
            )
        })
        .collect();
    let xs: String = (0..n)
        .step_by(7)
        .map(|i| {
            let text = if i == 0 {
                "Today".to_string()
            } else {
                (first + Duration::days(i)).format("%b %-d").to_string()
            };
            format!(
                "<span style='grid-column:{} / span {}'>{}</span>",
                i + 1,
                7.min(n - i),
                esc(&text)
            )
        })
        .collect();
    format!(
        "<div class=tl role=img aria-label='Charges due each day' style='--n:{n}'><div class=days>{days}</div>\
         <div class=xs aria-hidden=true>{xs}</div></div>"
    )
}

/// A dated value, for `dated`; TIP is its tooltip.
pub struct Point {
    pub date: NaiveDate,
    pub value: f64,
    pub tip: String,
}

/// "$3.48", for the scale of `dated`.
pub fn dollars(v: f64) -> String {
    money(Some(v), false)
}

/// "+5%" for 0.05, for the scale of `dated`.
pub fn percent(v: f64) -> String {
    match (v * 100.0).round() {
        0.0 => "0%".into(),
        p => format!("{p:+.0}%"),
    }
}

/// A scale from a round number at or below LO to one at or above HI, about four steps apart,
/// not below 0 when LO is not: (bottom, top, step).
fn span(lo: f64, hi: f64) -> (f64, f64, f64) {
    let (_, step) = scale((hi - lo).max(0.1 * hi.abs().max(lo.abs())).max(0.01));
    let bottom = (lo / step + 1e-9).floor() * step;
    let bottom = if lo >= 0.0 { bottom.max(0.0) } else { bottom };
    let top = ((hi / step - 1e-9).ceil() * step).max(bottom + step);
    (bottom, top, step)
}

/// POINTS on a time axis from FIRST to LAST joined by a line (with STEPS, each value holds
/// until the next), with a dot and a tooltip on each and the last labeled. The scale spans the
/// values only, labeled with FORMAT.
pub fn dated(
    points: &[Point],
    first: NaiveDate,
    last: NaiveDate,
    steps: bool,
    format: fn(f64) -> String,
    name: &str,
    height: u32,
) -> String {
    let (Some(lo), Some(hi)) = (
        points.iter().map(|p| p.value).reduce(f64::min),
        points.iter().map(|p| p.value).reduce(f64::max),
    ) else {
        return "<p class=mut>Not enough to draw yet.</p>".into();
    };
    let (bottom, top, step) = span(lo, hi);
    let days = (last - first).num_days().max(1) as f64;
    let x = |d: NaiveDate| (100.0 * (d - first).num_days() as f64 / days).clamp(0.0, 100.0);
    let y = |v: f64| 100.0 * (v - bottom) / (top - bottom);
    let mut line = String::new();
    for (i, p) in points.iter().enumerate() {
        if steps && i > 0 {
            line += &format!("{:.2},{:.2} ", x(p.date), 100.0 - y(points[i - 1].value));
        }
        line += &format!("{:.2},{:.2} ", x(p.date), 100.0 - y(p.value));
    }
    let area = match (points.first(), points.last()) {
        (Some(a), Some(b)) if points.len() > 1 => format!(
            "<polygon class=area points='{line}{:.2},100 {:.2},100'/>",
            x(b.date),
            x(a.date)
        ),
        _ => String::new(),
    };
    let dots: String = points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let label = if i + 1 == points.len() {
                // near the right end, it ends at its dot rather than past the chart
                format!(
                    "<span class='v{}'>{}</span>",
                    if x(p.date) > 85.0 { " end" } else { "" },
                    esc(&format(p.value))
                )
            } else {
                String::new()
            };
            format!(
                "<b style='left:{:.2}%;bottom:{:.2}%' title='{}'>{label}</b>",
                x(p.date),
                y(p.value),
                esc(&p.tip)
            )
        })
        .collect();
    let mut gridlines = String::new();
    let mut v = bottom;
    while v <= top + step * 0.001 {
        gridlines += &format!(
            "<div class='gl{}' style='bottom:{:.2}%'><span>{}</span></div>",
            if v.abs() < step * 0.001 && bottom < 0.0 {
                " zero"
            } else {
                ""
            },
            y(v),
            esc(&format(v))
        );
        v += step;
    }
    // a label at the start of each month, or of every few months, up to about eight
    let months = (last.year() - first.year()) * 12 + last.month() as i32 - first.month() as i32;
    let every = [1, 2, 3, 6, 12]
        .into_iter()
        .find(|k| months / k <= 8)
        .unwrap_or(12);
    let mut xl = String::new();
    let mut m = NaiveDate::from_ymd_opt(first.year(), first.month(), 1).unwrap_or(first);
    let mut shown = 0;
    while m <= last {
        if m >= first && (m.month0() as i32) % every == 0 {
            let text = if shown == 0 || m.month() == 1 {
                m.format("%b ’%y")
            } else {
                m.format("%b")
            };
            xl += &format!(
                "<span style='position:absolute;left:{:.2}%;transform:translateX(-50%)'>{text}</span>",
                x(m)
            );
            shown += 1;
        }
        m = m
            .checked_add_months(chrono::Months::new(1))
            .unwrap_or(last.succ_opt().unwrap_or(last));
    }
    let rows: String = points
        .iter()
        .map(|p| {
            format!(
                "<tr><td>{}</td><td class=n>{}</td></tr>",
                p.date.format("%B %-d, %Y"),
                esc(&format(p.value))
            )
        })
        .collect();
    format!(
        "<div class=chart role=img aria-label='{}'><div class=plot style='height:{height}px'>{gridlines}\
         <svg class=lines viewBox='0 0 100 100' preserveAspectRatio=none aria-hidden=true>{area}\
         <polyline class=k1 points='{line}'/></svg><div class=dots>{dots}</div></div>\
         <div class=xl style='position:relative;height:16px;display:block'>{xl}</div><details><summary>Show as a table\
         </summary><div class=wrap><table><tr><th>Date</th><th class=n>{}</th></tr>{rows}</table></div></details></div>",
        esc(name),
        esc(name)
    )
}

/// Shares of a whole as a ring, largest first as given (from the eighth on as "Other"), with
/// MIDDLE under the total in its middle, and a legend of each value and share, which may link.
pub fn donut(rows: &[Bar], middle: &str) -> String {
    let mut rows: Vec<&Bar> = rows.iter().filter(|r| r.value > 0.0).collect();
    let total: f64 = rows.iter().map(|r| r.value).sum();
    if total <= 0.0 {
        return "<p class=mut>Nothing to show yet.</p>".into();
    }
    let other = Bar {
        label: "Other".into(),
        value: rows.iter().skip(7).map(|r| r.value).sum(),
        mark: None,
        href: None,
        note: None,
    };
    if rows.len() > 7 {
        rows.truncate(7);
        rows.push(&other);
    }
    let class = |k: usize, r: &Bar| {
        if r.label == "Other" {
            "k0".to_string()
        } else {
            format!("k{}", k % 7 + 1)
        }
    };
    let mut ring = String::new();
    let mut keys = String::new();
    let mut start = 0.0;
    for (k, r) in rows.iter().enumerate() {
        let share = 100.0 * r.value / total;
        let tip = format!("{}: {} ({share:.0}%)", r.label, money(Some(r.value), false));
        // a gap of the panel's color between pieces
        let len = if share > 1.6 { share - 0.8 } else { share };
        ring += &format!(
            "<circle class={} r=15.9155 cx=21 cy=21 stroke-dasharray='{len:.3} {:.3}' stroke-dashoffset='{:.3}'>\
             <title>{}</title></circle>",
            class(k, r),
            100.0 - len,
            (125.0 - start) % 100.0,
            esc(&tip)
        );
        start += share;
        let label = match &r.href {
            Some(h) => format!("<a href='{}'>{}</a>", esc(h), esc(&r.label)),
            None => esc(&r.label),
        };
        keys += &format!(
            "<div class=dl title='{}'><i class={}></i><span class=lab>{label}</span><span class=n>{}<small>{share:.0}%</small>\
             </span></div>",
            esc(&tip),
            class(k, r),
            esc(&money(Some(r.value), false))
        );
    }
    format!(
        "<div class=donut><div class=ring role=img aria-label='{}'><svg viewBox='0 0 42 42'>{ring}</svg>\
         <div class=mid><b>{}</b><span>{}</span></div></div><div class=keys>{keys}</div></div>",
        esc(middle),
        esc(&short(total)),
        esc(middle)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_and_short_amounts() {
        assert_eq!(scale(2345.0), (3000.0, 1000.0));
        assert_eq!(scale(90.0), (100.0, 25.0));
        assert_eq!(scale(0.0), (1.0, 1.0));
        assert_eq!(short(950.0), "$950");
        assert_eq!(short(1234.0), "$1.2k");
        assert_eq!(short(-12_500.0), "-$12k");
    }

    #[test]
    fn charts_hold_their_figures() {
        let labels: Vec<(String, String)> = ["Jan", "Feb"]
            .iter()
            .map(|m| (m.to_string(), format!("{m} 2026")))
            .collect();
        let html = in_out(
            &labels,
            &[2000.0, 2100.0],
            &[1500.0, 2500.0],
            "Left over",
            200,
        );
        assert!(html.contains("Left over -$400.00") && html.contains("Money in"));
        assert!(!html.contains("NaN") && !html.contains("inf"));
        let html = stacked(
            &labels,
            &[
                Series {
                    name: "Food".into(),
                    values: vec![100.0, 50.0],
                },
                Series {
                    name: "Other".into(),
                    values: vec![10.0, 0.0],
                },
            ],
            200,
        );
        assert!(html.contains("class=k1") && html.contains("class=k0") && html.contains("$110.00"));
        let mut days = std::collections::HashMap::new();
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        days.insert(d("2026-11-03"), 40.0);
        let html = calendar(&days, d("2026-11-01"), d("2026-11-30"));
        assert!(html.contains("Tue, Nov 3: $40.00") && html.contains(">Nov<"));
        let items = [
            (d("2026-11-03"), "Rent".to_string(), 1500.0),
            (d("2026-11-03"), "<b>Phone</b>".to_string(), 40.0),
            (d("2026-11-20"), "Music".to_string(), 11.99),
        ];
        let html = timeline(d("2026-11-01"), d("2026-11-30"), &items);
        assert!(html.contains("--n:30") && html.matches("<i></i>").count() == 3);
        assert!(html.contains("Tue, Nov 3: Rent $1,500.00, &lt;b&gt;Phone&lt;/b&gt; $40.00"));
        assert!(html.contains("<span class=v>$1.5k</span>") && html.contains(">Today<"));
        assert!(html.contains("grid-column:29 / span 2'>Nov 29<"));
    }
}
