// A board drawn from shapes kept in nanometres. Every position is a whole number of nanometres, taken
// from the view's centre before it becomes a float, so it is exact however far in the view is.

struct View {
    // The point at the middle of the view: whole nanometres, and the rest of one.
    centre: vec2<i32>,
    rest: vec2<f32>,
    // Where that is on the screen, and the screen's size, in pixels.
    origin: vec2<f32>,
    size: vec2<f32>,
    // Pixels per nanometre, and per point.
    zoom: f32,
    point: f32,
    // 1 when the target turns what is written from linear light into sRGB.
    linear: u32,
    unused: u32,
};
@group(0) @binding(0) var<uniform> view: View;

// What a shape is, as gpu.rs has it.
const LINE: u32 = 1u;
const SNAP: u32 = 2u;
const CUT: u32 = 4u;
const DASH: u32 = 8u;
const ARC: u32 = 16u;

fn pixel(q: vec2<i32>) -> vec2<f32> {
    // By halves, which cannot run over however far apart the two are.
    let halves = (q >> vec2<u32>(1u)) - (view.centre >> vec2<u32>(1u));
    let odd = (q & vec2<i32>(1)) - (view.centre & vec2<i32>(1));
    let d = vec2<f32>(halves) * 2.0 + (vec2<f32>(odd) - view.rest);
    return view.origin + vec2<f32>(d.x, -d.y) * view.zoom;
}

fn clip(px: vec2<f32>) -> vec4<f32> {
    return vec4<f32>(px.x / view.size.x * 2.0 - 1.0, 1.0 - px.y / view.size.y * 2.0, 0.0, 1.0);
}

fn out_color(c: vec4<f32>) -> vec4<f32> {
    if view.linear == 0u {
        return c;
    }
    let low = c.rgb / 12.92;
    let high = pow((c.rgb + 0.055) / 1.055, vec3<f32>(2.4));
    return vec4<f32>(select(high, low, c.rgb < vec3<f32>(0.04045)), c.a);
}

struct Shape {
    @builtin(position) at: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
    // The middle of the box, and the way it lies.
    @location(1) @interpolate(flat) place: vec4<f32>,
    // Half its size, its corner radius; an arc's: radius, half its turn, half its width.
    @location(2) @interpolate(flat) box: vec4<f32>,
    @location(3) @interpolate(flat) style: u32,
};

// The middle of a line `width` wide, moved as egui moves it: an odd width onto a pixel's middle,
// an even one between two.
fn snapped(at: f32, width: f32) -> f32 {
    if width <= 1.0 || (u32(round(width)) & 1u) == 1u {
        return floor(at) + 0.5;
    }
    return round(at);
}

@vertex
fn shape_vs(
    @builtin(vertex_index) corner: u32,
    @location(0) ia: vec2<i32>,
    @location(1) ib: vec2<i32>,
    @location(2) high: f32,
    @location(3) round_by: f32,
    @location(4) from_zoom: f32,
    @location(5) style: u32,
    @location(6) color: vec4<f32>,
) -> Shape {
    var out: Shape;
    out.style = style;
    out.color = color;
    out.at = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    if color.a == 0.0 || view.zoom < from_zoom * view.point {
        return out;
    }
    let side = vec2<f32>(f32(corner & 1u) * 2.0 - 1.0, f32(corner >> 1u) * 2.0 - 1.0);
    var r = round_by * view.zoom;
    if (style & LINE) != 0u {
        r = max(r, 0.5 * view.point);
    }
    if (style & ARC) != 0u {
        let big = high * view.zoom;
        let middle = radians(f32(ib.x) / 1e6);
        let half_turn = radians(f32(ib.y) / 2e6);
        let way = vec2<f32>(cos(middle), -sin(middle));
        let near = big * cos(half_turn);
        let wide = select(big, big * sin(half_turn), half_turn < 1.5707963);
        let centre = pixel(ia);
        let along = select(near - r - 1.0, big + r + 1.0, side.x > 0.0);
        let px = centre + way * along + vec2<f32>(-way.y, way.x) * side.y * (wide + r + 1.0);
        out.place = vec4<f32>(centre, way);
        out.box = vec4<f32>(big, half_turn, r, 0.0);
        out.at = clip(px);
        return out;
    }
    var a = pixel(ia);
    var b = pixel(ib);
    // A dashed line's `high` is how far along the whole outline it begins.
    var h = select(high * view.zoom, 0.0, (style & DASH) != 0u);
    if (style & SNAP) != 0u && (style & LINE) != 0u {
        if ia.x == ib.x {
            a.x = snapped(a.x, 2.0 * r);
            b.x = a.x;
        }
        if ia.y == ib.y {
            a.y = snapped(a.y, 2.0 * r);
            b.y = a.y;
        }
    }
    let d = b - a;
    let long = length(d);
    var way = vec2<f32>(1.0, 0.0);
    if long > 0.0 {
        way = d / long;
    }
    var middle = (a + b) * 0.5;
    var half_size = vec2<f32>(long * 0.5 + r, h + r);
    if (style & SNAP) != 0u && (style & LINE) == 0u {
        // A rectangle square to the screen has its edges on whole pixels.
        let reach = select(half_size, half_size.yx, abs(way.y) > 0.5);
        let low = select(middle - reach, round(middle - reach), reach >= vec2<f32>(0.5));
        let top = select(middle + reach, round(middle + reach), reach >= vec2<f32>(0.5));
        middle = (low + top) * 0.5;
        half_size = (top - low) * 0.5;
        way = vec2<f32>(1.0, 0.0);
    }
    let px = middle + way * side.x * (half_size.x + 1.0) + vec2<f32>(-way.y, way.x) * side.y * (half_size.y + 1.0);
    out.place = vec4<f32>(middle, way);
    out.box = vec4<f32>(half_size, r, high);
    out.at = clip(px);
    return out;
}

@fragment
fn shape_fs(in: Shape) -> @location(0) vec4<f32> {
    let way = in.place.zw;
    let off = in.at.xy - in.place.xy;
    let q = vec2<f32>(dot(off, way), dot(off, vec2<f32>(-way.y, way.x)));
    let r = in.box.z;
    var d: f32;
    var most = 1.0;
    if (in.style & ARC) != 0u {
        let end = vec2<f32>(cos(in.box.y), sin(in.box.y));
        let p = vec2<f32>(q.x, abs(q.y));
        if p.y * end.x <= p.x * end.y || in.box.y >= 3.1415926 {
            // A hole under a pixel wide hides only so much; a dot drawn as a wide circle has none.
            let gap = in.box.x - r;
            let hole = clamp(0.5 + gap - length(p), 0.0, 1.0) * clamp(2.0 * gap, 0.0, 1.0);
            d = max(length(p) - in.box.x - r, hole - 0.5);
        } else {
            d = length(p - end * in.box.x) - r;
        }
    } else {
        let w = abs(q) - in.box.xy;
        if (in.style & CUT) != 0u {
            d = max(max(w.x, w.y), (w.x + w.y + r) * 0.70710678);
        } else {
            let c = w + r;
            d = length(max(c, vec2<f32>(0.0))) + min(max(c.x, c.y), 0.0) - r;
        }
        // Something thinner than a pixel covers only so much of it.
        most = min(1.0, 2.0 * min(in.box.x, in.box.y));
    }
    var cover = clamp(0.5 - d, 0.0, most);
    if (in.style & DASH) != 0u {
        // Six points drawn, four left out, counted from where the outline starts.
        let period = 10.0 * view.point;
        let s = fract((in.box.w * view.zoom + q.x + in.box.x - r) / period) * period;
        cover *= clamp(min(s, 6.0 * view.point - s) + 0.5, 0.0, 1.0);
    }
    return out_color(in.color * cover);
}

struct Fill {
    @builtin(position) at: vec4<f32>,
    @location(0) @interpolate(flat) color: vec4<f32>,
};

@vertex
fn fill_vs(@location(0) q: vec2<i32>, @location(1) color: vec4<f32>) -> Fill {
    return Fill(clip(pixel(q)), color);
}

@fragment
fn fill_fs(in: Fill) -> @location(0) vec4<f32> {
    return out_color(in.color);
}
