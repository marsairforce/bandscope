# syntax=docker/dockerfile:1
# Two images from one file:
#   docker build --target api -t bandscope-api .   Rust API (axum + sqlx), seeds itself on first start
#   docker build --target web -t bandscope-web .   nginx serving the SvelteKit build and proxying /api to the API
# `docker compose up --build` builds and wires both.

# ---------- API ----------
FROM rust:1-bookworm AS api-build
WORKDIR /src
# cache dependencies separately from our own code
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release && rm -rf src
COPY migrations ./migrations
# seed CSVs embedded as fallback (include_str!) and copied to runtime below
COPY data ./data
COPY src ./src
RUN touch src/main.rs && cargo build --release

FROM debian:bookworm-slim AS api
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --home-dir /app app && mkdir -p /app/db && chown app /app/db
WORKDIR /app
COPY --from=api-build /src/target/release/bandscope /usr/local/bin/bandscope
USER app
ENV BIND_ADDR=0.0.0.0:3000 \
    DATABASE_URL=sqlite:///app/db/bandscope.db?mode=rwc
EXPOSE 3000
VOLUME /app/db
ENTRYPOINT ["bandscope"]

# ---------- Web ----------
FROM node:24-alpine AS web-build
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web ./
RUN npm run build

FROM nginx:1.27-alpine AS web
COPY docker/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=web-build /web/build /usr/share/nginx/html
EXPOSE 80
