class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.111"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.111/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "8934d300c13161ce7c9ba1a8ddfbdf74de730209f710e4ca91c3f3525829c0bd"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.111/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "1095a90af298ebeea9fd26cf64e23d02eba8299bfe3792500679346e42ad7460"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.111/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "dd3990d9c60c60abddb890dc2f997e3a8981d201db543e968b0463fffce4c634"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.111/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "bd685e84cc7f5887407e066d2273057885da262f2c49a203ce5ce01af2cbc0e4"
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
