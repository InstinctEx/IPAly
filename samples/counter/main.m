#import <UIKit/UIKit.h>

extern const char *example_message(void) __attribute__((weak_import));

@interface Counter : UIViewController
@property(nonatomic, strong) UIButton *button;
@end

@implementation Counter
- (void)updateTitle {
    NSInteger count = [NSUserDefaults.standardUserDefaults integerForKey:@"count"];
    NSString *title = [NSString stringWithFormat:@"Add one · %ld saved", (long)count];
    [self.button setTitle:title forState:UIControlStateNormal];
}

- (void)increment {
    NSUserDefaults *defaults = NSUserDefaults.standardUserDefaults;
    [defaults setInteger:[defaults integerForKey:@"count"] + 1 forKey:@"count"];
    [self updateTitle];
}

- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    NSString *build = [NSBundle.mainBundle objectForInfoDictionaryKey:@"CFBundleVersion"];
    UILabel *label = [UILabel new];
    label.text = [NSString stringWithFormat:@"Counter · Build %@\n%@", build,
        example_message ? [NSString stringWithUTF8String:example_message()] : @"No library loaded"];
    label.textAlignment = NSTextAlignmentCenter;
    label.numberOfLines = 0;
    label.font = [UIFont preferredFontForTextStyle:UIFontTextStyleTitle2];
    label.adjustsFontForContentSizeCategory = YES;
    self.button = [UIButton buttonWithType:UIButtonTypeSystem];
    self.button.configuration = UIButtonConfiguration.filledButtonConfiguration;
    [self.button addTarget:self action:@selector(increment) forControlEvents:UIControlEventTouchUpInside];
    [self updateTitle];

    UIStackView *stack = [[UIStackView alloc] initWithArrangedSubviews:@[label, self.button]];
    stack.axis = UILayoutConstraintAxisVertical;
    stack.spacing = 24;
    stack.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:stack];
    UILayoutGuide *guide = self.view.layoutMarginsGuide;
    [NSLayoutConstraint activateConstraints:@[
        [stack.centerYAnchor constraintEqualToAnchor:guide.centerYAnchor],
        [stack.leadingAnchor constraintEqualToAnchor:guide.leadingAnchor],
        [stack.trailingAnchor constraintEqualToAnchor:guide.trailingAnchor],
        [self.button.heightAnchor constraintGreaterThanOrEqualToConstant:48],
    ]];
}
@end

@interface SceneDelegate : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@end
@implementation SceneDelegate
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
        options:(UISceneConnectionOptions *)options {
    self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    self.window.rootViewController = [Counter new];
    [self.window makeKeyAndVisible];
}
@end

@interface AppDelegate : UIResponder <UIApplicationDelegate>
@end
@implementation AppDelegate
@end

int main(int argc, char **argv) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass(AppDelegate.class));
    }
}
