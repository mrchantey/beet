RUN apt-get update \
	&& apt-get install -y --no-install-recommends openssh-server openssh-client unzip xz-utils \
	&& rm -rf /var/lib/apt/lists/*
RUN curl -sSfL https://github.com/opentofu/opentofu/releases/download/v1.13.10/tofu_1.13.10_linux_amd64.zip -o /tmp/tofu.zip \
	&& unzip -q /tmp/tofu.zip tofu -d /usr/local/bin \
	&& rm /tmp/tofu.zip \
	&& tofu version
RUN curl -sSfL https://ziglang.org/download/0.17.1/zig-x86_64-linux-0.17.1.tar.xz | tar -xJ -C /opt \
	&& ln -s /opt/zig-x86_64-linux-0.17.1/zig /usr/local/bin/zig \
	&& zig version
RUN cargo install --locked cargo-zigbuild@0.22.2 && rm -rf /usr/local/cargo/registry
