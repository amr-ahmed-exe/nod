FROM node:22-alpine AS ui-build
WORKDIR /app
RUN corepack enable
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile --ignore-scripts
COPY tsconfig.json vite.config.ts index.html ./
COPY src ./src
COPY desktop/ui ./desktop/ui
COPY desktop/scripts/build-ui.mjs ./desktop/scripts/build-ui.mjs
COPY scripts/assemble-rust-web.mjs ./scripts/assemble-rust-web.mjs
COPY public ./public
RUN ./node_modules/.bin/tsc --noEmit && ./node_modules/.bin/vite build && node desktop/scripts/build-ui.mjs && node scripts/assemble-rust-web.mjs && node scripts/assemble-rust-web.mjs --check

FROM rust:1-alpine AS rs-build
RUN apk add --no-cache musl-dev
WORKDIR /app
COPY src/apps ./src/apps
COPY src/shared ./src/shared
COPY desktop/release.json ./desktop/release.json
COPY link/Cargo.toml ./link/Cargo.toml
COPY link/src ./link/src
COPY nod-rs ./nod-rs
COPY --from=ui-build /app/nod-rs/web ./nod-rs/web
RUN cargo build --manifest-path nod-rs/Cargo.toml --release --no-default-features --locked

FROM alpine:3.21
ARG NOD_SOURCE_REVISION=""
LABEL org.opencontainers.image.revision=$NOD_SOURCE_REVISION
RUN apk add --no-cache ca-certificates libstdc++ tzdata curl docker-cli
WORKDIR /app
COPY --from=rs-build /app/nod-rs/target/release/nod /usr/local/bin/nod
RUN addgroup -g 1000 -S nod && adduser -u 1000 -S -G nod nod && mkdir -p /var/lib/nod/workspaces && chown -R 1000:1000 /var/lib/nod
USER nod
ENV NOD_DATA_DIR=/var/lib/nod
ENV NOD_HEADLESS=1
ENV NOD_SERVER=1
ENV NOD_HOST=0.0.0.0
ENV PORT=4310
EXPOSE 4310
HEALTHCHECK --interval=15s --timeout=5s --retries=10 CMD curl -fsS -H "Authorization: Bearer $NOD_AUTH_TOKEN" "http://127.0.0.1:${PORT:-4310}/api/health" | grep -Fq '"runtimeReady":true' || exit 1
CMD ["/usr/local/bin/nod", "--headless"]
