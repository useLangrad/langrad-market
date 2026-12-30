# The program is built before by ./build.sh, because its libraries come from a
# private repository.
FROM debian:trixie-slim
COPY build/langrad-market /usr/local/bin/langrad-market
COPY rules.json /rules.json
ENV LANGRAD_MARKET_HOME=/market
EXPOSE 8080
ENTRYPOINT ["langrad-market", "serve", "--listen", "0.0.0.0:8080", "--visitor", "X-Visitor", "--keep", "http://kept.internal", "--rules", "/rules.json"]
