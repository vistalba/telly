# Map: Go source -> Rust module

| Go (tellytv/telly, dependency) | Rust `src` |
|---|---|
| main.go (flags, start-up, validation) | main.rs |
| spf13/pflag, usage text | cli.rs, usage.txt |
| spf13/viper, mapstructure | viper.rs |
| sirupsen/logrus TextFormatter | logrus.rs, gofmt.rs |
| routes.go, gin, gin-contrib/cors, ginrus | web.rs |
| net/http Server (Go 1.17) | server.rs (hyper, since 2.1.0) |
| packr frontend, net/http FileServer (/manage) | manage.rs, frontend/ |
| lineup.go, providers (custom m3u) | lineup.rs |
| m3u parser (jamesnetherton/m3u) | m3u.rs |
| tellytv/go.xmltv | xmltv.rs |
| tellytv/go.schedulesdirect, MergeSchedulesDirectAndXMLTVProgramme | sd.rs, lineup.rs |
| encoding/xml Printer | goxml.rs |
| time.Parse, time.Duration.String | gotime.rs |
| net/url (Escape/Unescape/Parse) | gourl.rs |
| prometheus/client_golang | metrics.rs |
| koron/go-ssdp | ssdp.rs |
| Go panic and recovery texts | panic.rs |
| build info (version.Info) | build.rs |
