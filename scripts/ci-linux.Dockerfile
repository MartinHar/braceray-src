# Linux image for scripts/ci-local.sh: the CI job's system libraries on Debian + rustup.
FROM rust:1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \
      libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
      libxkbcommon-dev libssl-dev libgtk-3-dev \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add rustfmt clippy
WORKDIR /src
