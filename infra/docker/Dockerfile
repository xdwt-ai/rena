# Dockerfile — rena（多阶段构建，生产镜像）
#
# 构建：docker build -t quay.io/xingdongweitu/rena:0.12.1 -f infra/docker/Dockerfile .
#   （仓库根为 context；开源官方发布镜像为 quay.io/xingdongweitu/rena；本地构建可按需自定义 tag）
#
# 形态决策（批 BH ADR-BH1）：
# - builder 用 rust 官方 slim（glibc 动态链接）——rena disk 存储有 WAL/mmap 面，
#   musl 静态编译的 mmap 兼容性风险不值当；distroless 调试难不取；
# - 只构建 rena（统一服务端入口）；
# - 全量拷贝一次编（无 cargo-chef/dummy 层缓存）——镜像构建是低频产出操作；
#   rena 迭代频繁需要反复构建时再引入缓存分层（按需归口）；
# - runtime 装 ca-certificates + curl（健康检查 /$/ping 用）。

# --- build stage ---
FROM rust:1.96-slim-trixie@sha256:31ee7fc65186be7e0e0ccb3f2ca305f14e4739e7642a1ae65753aa5d7b874523 AS build
ARG RENA_APT_MIRROR=
# The Rust builder already contains CA certificates. Use authenticated Debian
# transport here; the minimal runtime bootstraps its CA package separately.
RUN mirror="${RENA_APT_MIRROR:-https://deb.debian.org}"; \
    case "$mirror" in http://*|https://*) ;; *) mirror="http://$mirror";; esac; \
    sed -i "s|http://deb.debian.org|$mirror|g;s|https://deb.debian.org|$mirror|g" /etc/apt/sources.list.d/*.sources
# 官方发布镜像默认包含 Kafka 流式摄入。需要验证最小无 Kafka 形态时显式传：
#   --build-arg RENA_CARGO_FEATURES=
ARG RENA_CARGO_FEATURES=kafka
# 控制构建峰值内存；仅影响builder，不改变产品功能。
ARG RENA_CARGO_JOBS=2
ENV CARGO_BUILD_JOBS=${RENA_CARGO_JOBS}
# openssl-sys 需要 pkg-config + libssl-dev，tikv-jemalloc-sys（#149）构建期需要 make（不进入 runtime 镜像）
RUN apt-get -o Acquire::Retries=3 update \
    && apt-get -o Acquire::Retries=3 install -y --no-install-recommends pkg-config libssl-dev make \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY . .
# cache mount：cargo target/ 持久化缓存卷——增量编译跨构建存活（首次全编 ~2h，
# 后续迭代构建只重编变更 crate 分钟级）；产物必须 cp 出挂载点（RUN 结束即卸载）
RUN --mount=type=cache,target=/build/target,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    if [ -n "$RENA_CARGO_FEATURES" ]; then \
      cargo build --locked --release -p rena --jobs "$RENA_CARGO_JOBS" --features "$RENA_CARGO_FEATURES"; \
    else \
      cargo build --locked --release -p rena --jobs "$RENA_CARGO_JOBS"; \
    fi && \
    cp /build/target/release/rena /rena-full
# 剥离调试符号：release 二进制 ~227MB → ~50MB（BuildKit 大文件 COPY 边界问题规避
# ——Docker Desktop short read 实锤；镜像体积收益）
RUN strip /rena-full

# --- runtime stage ---
FROM debian:13.8-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
ARG RENA_VERSION=0.12.1
ARG RENA_GIT_COMMIT=unknown
LABEL org.opencontainers.image.version="${RENA_VERSION}" \
      org.opencontainers.image.revision="${RENA_GIT_COMMIT}"
ARG RENA_APT_MIRROR=
# Bootstrap trusted public CA roots from the pinned builder and point Debian 13's
# OpenSSL-backed apt HTTPS transport at ca-certificates.crt until ca-certificates installs.
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
RUN mirror="${RENA_APT_MIRROR:-https://deb.debian.org}"; \
    case "$mirror" in http://*|https://*) ;; *) mirror="http://$mirror";; esac; \
    sed -i "s|http://deb.debian.org|$mirror|g;s|https://deb.debian.org|$mirror|g" /etc/apt/sources.list.d/*.sources
RUN DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=3 -o Acquire::https::CaInfo=/etc/ssl/certs/ca-certificates.crt update \
    && DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=3 -o Acquire::https::CaInfo=/etc/ssl/certs/ca-certificates.crt upgrade -y \
    && DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=3 -o Acquire::https::CaInfo=/etc/ssl/certs/ca-certificates.crt install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
# #149：crates/rena 在 Linux 默认内置 tikv-jemallocator（jemalloc 5.4 + 后台页归还），消除 glibc MALLOC_ARENA_MAX 手工调参依赖
COPY --from=build /rena-full /usr/local/bin/rena
# 数据卷：disk 存储根（挂载点由消费方 compose 定义）
VOLUME /data
EXPOSE 3045
# 入口固定 rena；参数经 compose command: 数组覆盖（兼容常见容器编排的 entrypoint+command 用法）。缺省命令 = 最小可跑形态（无 auth——生产必须覆盖）。
ENTRYPOINT ["rena"]
CMD ["serve", "--storage", "disk", "--dir", "/data", "--port", "3045"]
