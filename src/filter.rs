//! Блокировка трекеров и рекламных сетей. Правило срабатывает только для сторонних запросов.
const HOSTS: &[&str] = &[
    "2mdn.net", "3lift.com", "a-ads.com", "adcolony.com", "adform.net", "adfox.ru", "adhigh.net", "admitad.com", "admob.com", "adnxs.com", "adriver.ru",
    "adroll.com", "adsafeprotected.com", "adsrvr.org", "adtech.de", "adtechus.com", "advertising.com", "adzerk.net", "amazon-adsystem.com", "amplitude.com",
    "an.yandex.ru", "app-measurement.com", "appsflyer.com", "atdmt.com", "bat.bing.com", "betweendigital.com", "bidr.io", "bidswitch.net", "bluekai.com",
    "bounceexchange.com", "branch.io", "bugsnag.com", "buzzoola.com", "casalemedia.com", "chartbeat.com", "chartbeat.net", "clarity.ms", "clickcease.com",
    "contextweb.com", "counter.yadro.ru", "crazyegg.com", "criteo.com", "criteo.net", "crwdcntrl.net", "demdex.net", "digitaltarget.ru", "doubleclick.net",
    "doubleverify.com", "everesttech.net", "exelator.com", "exponential.com", "facebook.net", "fullstory.com", "google-analytics.com", "googleadservices.com",
    "googlesyndication.com", "googletagmanager.com", "googletagservices.com", "gumgum.com", "heapanalytics.com", "hotjar.com", "hotjar.io", "imrworldwide.com",
    "indexww.com", "innovid.com", "insightexpressai.com", "intentmedia.net", "kissmetrics.com", "krxd.net", "lijit.com", "liveinternet.ru", "liveramp.com",
    "luckyorange.com", "marketo.net", "mathtag.com", "mc.yandex.com", "mc.yandex.ru", "media.net", "mediaplex.com", "mgid.com", "mixpanel.com", "moatads.com",
    "mookie1.com", "mouseflow.com", "mxpnl.com", "newrelic.com", "nr-data.net", "onetag-sys.com", "openx.net", "optimizely.com", "otm-r.com", "outbrain.com",
    "pardot.com", "perfectaudience.com", "permutive.com", "propellerads.com", "pubmatic.com", "pushwoosh.com", "quantcast.com", "quantcount.com", "quantserve.com",
    "revcontent.com", "rlcdn.com", "rubiconproject.com", "scorecardresearch.com", "segment.com", "segment.io", "serving-sys.com", "sharethis.com", "sharethrough.com",
    "smartadserver.com", "solocpm.com", "spotxchange.com", "statcounter.com", "stats.wp.com", "taboola.com", "tapad.com", "teads.tv", "tidaltv.com", "tiktokv.com",
    "tns-counter.ru", "top-fwz1.mail.ru", "tradedoubler.com", "tribalfusion.com", "turn.com", "uuidksinc.net", "vidible.tv", "weborama-tech.ru", "weborama.fr",
    "yabs.yandex.ru", "yieldmo.com", "zedo.com", "zemanta.com",
];
pub fn blocked(host: &str, first_party_site: &str) -> bool {
    if crate::url::site_of(host) == first_party_site { return false; }
    let mut h = host;
    loop {
        if HOSTS.binary_search(&h).is_ok() { return true; }
        match h.find('.') { Some(i) => h = &h[i + 1..], None => return false }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn sorted() { let mut v = HOSTS.to_vec(); v.sort(); for (a, b) in v.iter().zip(HOSTS) { assert_eq!(a, b); } }
    #[test] fn works() { assert!(blocked("www.google-analytics.com", "habr.com")); assert!(!blocked("habr.com", "habr.com")); assert!(blocked("stats.g.doubleclick.net", "x.com")); assert!(!blocked("notdoubleclick.net", "x.com")); }
}
