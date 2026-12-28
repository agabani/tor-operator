set shell := ["bash", "-uc"]
set windows-shell := ["powershell.exe", "-NoLogo", "-Command"]

GIT_COMMIT := `git rev-parse --verify --short HEAD`

TOOLS := read("tools/Cargo.toml")
CARGO_AUDITABLE := replace_regex(TOOLS, '(?s).*\ncargo-auditable = "=([^"]+)".*', '$1')
CARGO_BUNDLE_LICENSES := replace_regex(TOOLS, '(?s).*\ncargo-bundle-licenses = "=([^"]+)".*', '$1')
CARGO_DENY := replace_regex(TOOLS, '(?s).*\ncargo-deny = "=([^"]+)".*', '$1')
CARGO_LLVM_COV := replace_regex(TOOLS, '(?s).*\ncargo-llvm-cov = "=([^"]+)".*', '$1')
CARGO_RELEASE := replace_regex(TOOLS, '(?s).*\ncargo-release = "=([^"]+)".*', '$1')
MDBOOK := replace_regex(TOOLS, '(?s).*\nmdbook = "=([^"]+)".*', '$1')

help:
  @just --list

auditable-install:
  @cargo install cargo-auditable --locked --version {{CARGO_AUDITABLE}}

build:
  @cargo build --locked --release

cli-controller-run:
  @cargo run -- controller run

# Writes the CRDs to the chart and the docs
cli-crd-generate:
  @cargo run -- crd generate --format helm --output ./charts/tor-operator/templates
  @cargo run -- crd generate --format yaml --output ./docs/custom_resource_definitions

cli-onion-key-generate-example:
  @{{ if path_exists("./example/secrets/onionkey") == "true" { "" } else { "mkdir -p ./example/secrets/onionkey" } }}
  @{{ if path_exists("./example/secrets/onionkey/hostname") == "true" { "" } else { "cargo run -- onion-key generate --output ./example/secrets/onionkey" } }}

# Writes the docs' command-line help
cli-markdown-generate:
  @cargo run -- internal markdown generate --output ./docs/installation/cli_help.md

cli-onion-key-generate:
  @cargo run -- onion-key generate

# Run it before tagging a release, which needs it to pass. On Windows, from Git Bash
containers-check-published:
  @bash ./containers/check_published.sh

coverage:
  @cargo llvm-cov --locked --workspace --all-features --html
  @cargo llvm-cov report --summary-only

coverage-install:
  @rustup component add llvm-tools-preview
  @cargo install cargo-llvm-cov --locked --version {{CARGO_LLVM_COV}}

deny:
  @cargo deny check

deny-install:
  @cargo install cargo-deny --locked --version {{CARGO_DENY}}

docker-build: docker-build-onion-balance docker-build-tor docker-build-tor-operator

docker-buildx-build: docker-buildx-build-onion-balance docker-buildx-build-tor docker-buildx-build-tor-operator

docker-build-onion-balance:
  docker buildx build --load \
    --tag agabani/onion-balance:{{GIT_COMMIT}} \
    ./containers/onion-balance

docker-buildx-build-onion-balance:
  docker buildx build \
    --platform linux/amd64,linux/arm64 \
    --tag agabani/onion-balance:{{GIT_COMMIT}} \
    ./containers/onion-balance

docker-build-tor:
  docker buildx build --load \
    --tag agabani/tor:{{GIT_COMMIT}} \
    ./containers/tor

docker-buildx-build-tor:
  docker buildx build \
    --platform linux/amd64,linux/arm64 \
    --tag agabani/tor:{{GIT_COMMIT}} \
    ./containers/tor

docker-build-tor-operator:
  docker buildx build --load \
    --tag agabani/tor-operator:{{GIT_COMMIT}} \
    .

docker-buildx-build-tor-operator:
  docker buildx build \
    --platform linux/amd64,linux/arm64 \
    --tag agabani/tor-operator:{{GIT_COMMIT}} \
    .

docker-load: docker-load-onion-balance docker-load-tor docker-load-tor-operator

docker-load-onion-balance:
  @docker load --input agabani-onion-balance.tar

docker-load-tor:
  @docker load --input agabani-tor.tar

docker-load-tor-operator:
  @docker load --input agabani-tor-operator.tar

docker-run-onion-balance: docker-build-onion-balance
  @docker run --rm agabani/onion-balance:{{GIT_COMMIT}}

docker-run-tor: docker-build-tor
  @docker run --rm agabani/tor:{{GIT_COMMIT}}

docker-run-tor-operator: docker-build-tor-operator
  @docker run --rm agabani/tor-operator:{{GIT_COMMIT}}

docker-save: docker-save-onion-balance docker-save-tor docker-save-tor-operator

docker-save-onion-balance:
  @docker save --output agabani-onion-balance.tar agabani/onion-balance:{{GIT_COMMIT}}

docker-save-tor:
  @docker save --output agabani-tor.tar agabani/tor:{{GIT_COMMIT}}

docker-save-tor-operator:
  @docker save --output agabani-tor-operator.tar agabani/tor-operator:{{GIT_COMMIT}}

format:
  @cargo fmt

format-check:
  @cargo fmt --all -- --check

generate: cli-crd-generate cli-markdown-generate license

# Checks the chart, with its defaults and with each value that changes what it renders
helm-lint:
  @helm lint --strict ./charts/tor-operator/
  @helm lint --strict ./charts/tor-operator/ --set 'scope.namespaces={a}' --set 'podNetwork.ipFamilies={IPv6}' --set tests.extended=true
  @helm lint --strict ./charts/tor-operator/ --set customResourceDefinition.create=false --set rbac.create=false --set serviceAccount.create=false

kube-clean:
  @tilt down

# Loads the images into the kind cluster
kube-load:
  @kind load docker-image agabani/onion-balance:{{GIT_COMMIT}} agabani/tor:{{GIT_COMMIT}} agabani/tor-operator:{{GIT_COMMIT}}

# Runs everything in the local cluster with Tilt, and rebuilds on changes
kube-run: cli-onion-key-generate-example
  @tilt up

# Installs the chart, and runs its tests
kube-test:
  @kubectl create namespace tor-operator --dry-run=client --output yaml | kubectl apply --filename -
  @kubectl label namespace tor-operator --overwrite pod-security.kubernetes.io/enforce=restricted
  @helm upgrade tor-operator ./charts/tor-operator/ \
    --install \
    --namespace tor-operator \
    --set env.ONION_BALANCE_IMAGE_URI.value=agabani/onion-balance:{{GIT_COMMIT}} \
    --set env.TOR_IMAGE_URI.value=agabani/tor:{{GIT_COMMIT}} \
    --set image.repository=agabani/tor-operator \
    --set-string image.tag={{GIT_COMMIT}} \
    --set tests.extended=true \
    --set tests.timeoutSeconds=840
  @helm test tor-operator --namespace tor-operator --timeout 15m0s

# Checks the examples against the API server
kube-test-example:
  @kubectl apply --server-side --filename ./docs/custom_resource_definitions/
  @kubectl wait --for condition=established --timeout 60s customresourcedefinitions --all
  @helm template example ./example/ | kubectl apply --dry-run=server --filename -

# Checks that the API server rejects invalid resources, after kube-test-example applies the definitions
kube-test-invalid:
  @bash ./tests/fixtures/invalid/check.sh

# Shows why the tests failed. Helm is already deleting the tor pods, so they come first
kube-test-logs:
  -@kubectl get pods --namespace tor-operator
  -@kubectl logs --namespace tor-operator --selector app.kubernetes.io/managed-by=tor-operator --all-containers --ignore-errors --prefix --tail 20
  -@kubectl logs --namespace tor-operator tor-operator-test-ready
  -@kubectl logs --namespace tor-operator deployment/tor-operator --tail 100
  -@kubectl events --namespace tor-operator --types Warning

# Writes the docs' third-party licenses
license:
  @cargo bundle-licenses --format yaml --output docs/licenses/third_party.yaml

license-install:
  @cargo install cargo-bundle-licenses --locked --version {{CARGO_BUNDLE_LICENSES}}

lint:
  @cargo clippy --locked --all-targets -- -D warnings

mdbook-build:
  @mdbook build

mdbook-install:
  @cargo install mdbook --locked --version {{MDBOOK}}

mdbook-serve:
  @mdbook serve

# Also regenerates files, as the real one does
release-dryrun version:
  @cargo release {{version}}

# Commits the new version, for a pull request. Once that is merged and main's CI has passed, tag the merge commit
release-execute version:
  @cargo release {{version}} --execute

release-install:
  @cargo install cargo-release --locked --version {{CARGO_RELEASE}}

test-unit:
  @cargo test --locked

# Builds the images and tests them in the kind cluster
test-e2e: docker-build kube-load kube-test

# Checks that the pods cope with outages and restarts, in a kind cluster of its own. A failure leaves the cluster running
test-resilience $KUBECONFIG="target/resilience.kubeconfig": docker-build-tor-operator
  @kind delete cluster --name tor-operator-resilience
  @kind create cluster --name tor-operator-resilience --wait 2m
  @kind load docker-image agabani/tor-operator:{{GIT_COMMIT}} --name tor-operator-resilience
  @helm install tor-operator ./charts/tor-operator/ \
    --create-namespace \
    --namespace tor-operator \
    --set image.repository=agabani/tor-operator \
    --set-string image.tag={{GIT_COMMIT}} \
    --wait
  @cargo test --locked --test resilience -- --ignored
  @kind delete cluster --name tor-operator-resilience
