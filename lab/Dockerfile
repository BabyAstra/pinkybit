FROM rust:1.91.1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends clang
WORKDIR /base
COPY Cargo.toml Cargo.lock ./
COPY compiler ./compiler
COPY runtime ./runtime
COPY stdlib ./stdlib
COPY tests ./tests
COPY examples ./examples
COPY lab/verify.sh ./verify.sh
RUN cargo vendor --locked /vendor > /vendor-config
USER 10001:10001
ENTRYPOINT ["/bin/bash","/base/verify.sh"]
