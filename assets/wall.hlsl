// Живая картинка стартовой страницы. Сборка: tools/shaders.ps1
// Координаты q — пиксели исходного рисунка 470x414.
cbuffer C : register(b0) { float4 crop; float4 st; float4 bg; float4 ex; } // crop: x y w h; st: время, взгляд x, взгляд y, веки 0..1; ex: ширина затухания
Texture2D tx : register(t0); SamplerState sm : register(s0);
struct V { float4 p : SV_Position; float2 uv : TEXCOORD0; };
V vs(uint i : SV_VertexID) { V o; o.uv = float2((i << 1) & 2, i & 2); o.p = float4(o.uv * float2(2, -2) + float2(-1, 1), 0, 1); return o; }

float blob(float2 q, float2 c, float2 r) { float2 d = (q - c) / r; return exp(-dot(d, d)); }
// Веко: область глаза сжимается к нижнему краю, кожа над ним растягивается
float2 lid(float2 q, float2 c, float a, float hw, float low, float h, float shut) {
    float s, k; sincos(a, s, k);
    float2 d = q - c; float u = d.x * k + d.y * s, v = -d.x * s + d.y * k;
    float w = shut * smoothstep(1.0, 0.62, abs(u) / hw);
    float t = low - v, H = h * 2.3;
    if (w <= 0.001 || t <= 0 || t >= H) return q;
    float e = h * (1 - 0.66 * w);
    float n = t < e ? t * h / e : h + (t - e) * (H - h) / (H - e);
    v = low - n;
    return c + float2(u * k - v * s, u * s + v * k);
}
float4 ps(V i) : SV_Target {
    float T = st.x; float2 q = crop.xy + i.uv * crop.zw, o = q;
    // Дыхание: плечи поднимаются сильнее, голова чуть покачивается
    float br = sin(T * 1.35), head = blob(q, float2(235, 95), float2(120, 120));
    float body = smoothstep(190, 400, q.y);
    q.y += br * (0.9 * head + 1.9 * body * (1 - head));
    q.x += (q.x - 215) * br * 0.0035 * body;
    float an = sin(T * 0.47) * 0.007 * head; float2 hc = q - float2(235, 215); q = float2(235, 215) + hc + float2(-hc.y, hc.x) * an;
    // Поворот вслед за курсором: ближнее сдвигается сильнее дальнего
    float hand = blob(q, float2(255, 200), float2(70, 70));
    q -= st.yz * float2(3.4, 2.2) * (head * 0.75 + hand * 0.45);
    // Волосы: бегущая волна, сильнее к кончикам; лицо и рука неподвижны
    float keep = 1 - saturate(blob(q, float2(235, 125), float2(62, 62)) * 1.5 + hand);
    float R = smoothstep(300, 350, q.x) * smoothstep(70, 330, q.y);
    float L = smoothstep(215, 130, q.x) * smoothstep(70, 220, q.y) * smoothstep(20, 80, q.x) * smoothstep(414, 300, q.y);
    float gust = 0.72 + 0.28 * sin(T * 0.31) + 0.2 * sin(T * 0.83 + 1.3);
    float w1 = sin(q.y * 0.030 - T * 1.55 + q.x * 0.012), w2 = sin(q.y * 0.071 - T * 2.6 + q.x * 0.035 + 1.7);
    float2 sw = float2(w1 * 5.2 + w2 * 1.5, cos(q.y * 0.026 - T * 1.3) * 1.6);
    q += sw * gust * keep * (R + L * 0.62);
    float low = smoothstep(290, 400, q.x) * smoothstep(250, 400, q.y); q.x += low * sin(T * 1.1 + q.y * 0.045) * 2.4 * gust;
    q = lid(q, float2(199, 104), 0.20, 24, 7.5, 16, st.w);
    q = lid(q, float2(268, 130), 0.34, 24, 7.0, 15, st.w);
    float g = tx.Sample(sm, q / float2(470, 414)).r;
    // Свет: мягкое сияние за спиной, края уходят в темноту
    float2 lp = (o - float2(255 + 14 * sin(T * 0.21), 150)) / float2(330, 330);
    float lit = lerp(0.36, 0.97, exp(-dot(lp, lp) * 1.35)) + 0.02 * sin(T * 0.9);
    float hi = smoothstep(0.55, 0.95, g);
    g = lerp(g, g * lit, hi);
    float f = smoothstep(1.0, 1.0 - ex.x, i.uv.x + 0.05 * (i.uv.y - 0.5));
    float3 c = lerp(bg.rgb, float3(g, g, g * 1.012), f);
    // Дизеринг против полос на градиенте
    c += (frac(sin(dot(i.p.xy, float2(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
    return float4(c, 1);
}
