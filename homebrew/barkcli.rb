class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.84"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.84/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "aa54c35f948ffc230cc801127b456e7ad21d1c93d05fe20f55db64be52c0cd4e"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.84/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "b6976ca92c431cb2d8046fae742a086cbed64a2f817480f7b3ea5bf1f0d32695"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.84/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "efba19ac284fc1c837b91d23fb6d24d68aec6d3a6adc0070593b0c5758ccabe0"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.84/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "8055ed7aa9d6e3f64af4f678dc90169e05596f38e257989dbbe76248269492ab"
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
