class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.114"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.114/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "a94017e60e07459f0c6620dfc3f40cf578318ce792a10c3b3d06e82082d59fa4"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.114/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "03483028a73d872ba6fadecbd30529ebc39355ace35676844bc2520c16042133"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.114/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "a519766821ff19e594322ed0d25a2870ee1d1571dba84ec64004b9c408c27fdd"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.114/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "7bcb14abd6dfe83362104ca6ef3f040556b310d1cf3fb4147906a25d02f28d0e"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end
