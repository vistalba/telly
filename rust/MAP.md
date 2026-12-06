# MAP: Go-Quelle -> Rust-Modul

| Go (tellytv/telly, Abhängigkeit) | Rust `rust/app/src` |
|---|---|
| main.go (Flags, Start, Validierung) | main.rs |
| spf13/pflag, Usage-Text | cli.rs, usage.txt |
| spf13/viper, mapstructure | viper.rs |
| sirupsen/logrus TextFormatter | logrus.rs, gofmt.rs |
| routes.go, gin, gin-contrib/cors, ginrus | web.rs |
| net/http Server (Go 1.17) | gohttp.rs |
| packr Frontend, net/http FileServer (/manage) | manage.rs, frontend/ |
| lineup.go, providers (custom m3u) | lineup.rs |
| m3u-Parser (jamesnetherton/m3u) | m3u.rs |
| tellytv/go.xmltv | xmltv.rs |
| encoding/xml Printer | goxml.rs |
| time.Parse, time.Duration.String | gotime.rs |
| net/url (Escape/Unescape/Parse) | gourl.rs |
| prometheus/client_golang | metrics.rs |
| koron/go-ssdp | ssdp.rs |
| Go-Panic- und Recovery-Texte | panic.rs |
| build-Info (version.Info) | build.rs |
