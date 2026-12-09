class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.83"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.83/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "4e5a409044b5e47cb9fd1211d613e0473fe758ce51f6e2cc35de5ffd0065e7ba"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.83/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "f163336b974b87dd59f15860275d7ec2a3778e125176829736e6cede794de443"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.83/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "d3a34d582d060b8ec984528a5458686c608f34f8151d5b850d2d4255e492edc3"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.83/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "49675a33c111ed2cf11338b719be6bbef126e41bf65e01027ef1c4477873140e"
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
