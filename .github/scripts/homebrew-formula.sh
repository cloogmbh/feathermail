#!/bin/sh
# Prints the Homebrew formula for a release: homebrew-formula.sh 0.2.0 dist/SHA256SUMS
set -eu
version="$1"
sums="$2"
base="https://github.com/cloogmbh/feathermail/releases/download/v$version"
sha() { grep " feathermail-$1.tar.gz\$" "$sums" | cut -d ' ' -f 1; }

cat <<RUBY
class Feathermail < Formula
  desc "Local mail catcher for development and tests"
  homepage "https://feathermail.cloo-gmbh.de"
  version "$version"
  license "MIT"

  on_macos do
    on_arm do
      url "$base/feathermail-aarch64-apple-darwin.tar.gz"
      sha256 "$(sha aarch64-apple-darwin)"
    end
    on_intel do
      url "$base/feathermail-x86_64-apple-darwin.tar.gz"
      sha256 "$(sha x86_64-apple-darwin)"
    end
  end

  on_linux do
    on_arm do
      url "$base/feathermail-aarch64-unknown-linux-musl.tar.gz"
      sha256 "$(sha aarch64-unknown-linux-musl)"
    end
    on_intel do
      url "$base/feathermail-x86_64-unknown-linux-musl.tar.gz"
      sha256 "$(sha x86_64-unknown-linux-musl)"
    end
  end

  def install
    bin.install "feathermail"
  end

  service do
    run [opt_bin/"feathermail", "serve"]
    keep_alive true
    log_path var/"log/feathermail.log"
    error_log_path var/"log/feathermail.log"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/feathermail --version")
  end
end
RUBY
